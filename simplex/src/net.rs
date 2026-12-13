// network stack: e1000 NIC driver over PCI, smoltcp for ARP/IPv4/UDP/TCP,
// sockets exposed as file descriptors. the device is polling-only (no
// IRQ): every socket syscall drives iface.poll(). DMA memory (rings and
// packet buffers) comes from a physically contiguous frame block managed
// by a second allocator - buddy_system_allocator - so descriptors never
// straddle a physical page boundary.
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use spin::Mutex;

use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::tcp;
use smoltcp::socket::udp;
use smoltcp::time::Instant;
use smoltcp::wire::{EthernetAddress, HardwareAddress, IpAddress, IpCidr, Ipv4Address};

use crate::frame::io::{inl, outl};
use crate::log;

// bootloader maps all physical memory at this fixed offset
const PHYSMAP: u64 = 0x3000_0000_0000;

const PCI_CONFIG_ADDR: u16 = 0xCF8;
const PCI_CONFIG_DATA: u16 = 0xCFC;

// intel 82540em (qemu -device e1000)
const E1000_VENDOR: u32 = 0x8086;
const E1000_DEVICE: u32 = 0x100E;

// pci command register bits: io space, memory space, bus master (dma)
const PCI_CMD_IO: u32 = 1;
const PCI_CMD_MEM: u32 = 2;
const PCI_CMD_MASTER: u32 = 4;

// register offsets from BAR0
const REG_CTRL: u64 = 0x0000;
const REG_STATUS: u64 = 0x0008;
const REG_IMC: u64 = 0x00D8;
const REG_RCTL: u64 = 0x0100;
const REG_TCTL: u64 = 0x0400;
const REG_RDBAL: u64 = 0x2800;
const REG_RDBAH: u64 = 0x2804;
const REG_RDLEN: u64 = 0x2808;
const REG_RDH: u64 = 0x2810;
const REG_RDT: u64 = 0x2818;
const REG_TDBAL: u64 = 0x3800;
const REG_TDBAH: u64 = 0x3804;
const REG_TDLEN: u64 = 0x3808;
const REG_TDH: u64 = 0x3810;
const REG_TDT: u64 = 0x3818;
const REG_RAL: u64 = 0x5400;
const REG_RAH: u64 = 0x5404;

const RX_RING_N: usize = 32;
const TX_RING_N: usize = 32;
const BUF_SIZE: usize = 2048;
// rings (2 x 512B) + 64 packet buffers (2KB each) = ~132KB, padded to 256KB
const DMA_FRAMES: u64 = 64;
const DMA_BYTES: usize = 256 * 1024;
// buddy pool: 12 orders = max block 2^11 = 2KB (packet buffer size)
const DMA_POOL_ORDERS: usize = 12;

bitflags::bitflags! {
    struct Ctrl: u32 {
        const RST = 1 << 26;
        const SLU = 1 << 6;
    }
    struct RCtl: u32 {
        const EN = 1 << 1;
        const UPE = 1 << 3;
        const MPE = 1 << 4;
        const BAM = 1 << 15;
    }
    struct TCtl: u32 {
        const EN = 1 << 1;
        const PSP = 1 << 3;
        const CT = 0x0F << 4;
    }
    struct RxStatus: u8 {
        const DD = 0x01;
        const EOP = 0x02;
    }
    struct TxCmd: u8 {
        const EOP = 0x01;
        const IFCS = 0x02;
        const RS = 0x08;
    }
    struct TxStatus: u8 {
        const DD = 0x01;
    }
}

#[repr(C)]
struct RxDesc {
    addr: u64,
    length: u16,
    chksum: u16,
    status: u8,
    err: u8,
    special: u16,
    _pad: u16,
}

#[repr(C)]
struct TxDesc {
    addr: u64,
    length: u16,
    cso: u8,
    cmd: u8,
    status: u8,
    css: u8,
    special: u16,
}

struct EthDev {
    mmio: u64,
    rx_ring: u64,
    tx_ring: u64,
    rx_bufs: [u64; RX_RING_N],
    tx_bufs: [u64; TX_RING_N],
    rx_next: usize,
    tx_head: usize,
    tx_reclaim: usize,
    rx_count: u64,
    tx_count: u64,
}

impl EthDev {
    fn reg_read(&self, off: u64) -> u32 {
        unsafe { core::ptr::read_volatile((PHYSMAP + self.mmio + off) as *const u32) }
    }

    fn reg_write(&self, off: u64, v: u32) {
        unsafe { core::ptr::write_volatile((PHYSMAP + self.mmio + off) as *mut u32, v) }
    }

    fn rx_desc(&self, i: usize) -> *mut RxDesc {
        (PHYSMAP + self.rx_ring + (i * 16) as u64) as *mut RxDesc
    }

    fn tx_desc(&self, i: usize) -> *mut TxDesc {
        (PHYSMAP + self.tx_ring + (i * 16) as u64) as *mut TxDesc
    }

    fn mac(&self) -> [u8; 6] {
        let lo = self.reg_read(REG_RAL);
        let hi = self.reg_read(REG_RAH) as u16;
        [
            lo as u8,
            (lo >> 8) as u8,
            (lo >> 16) as u8,
            (lo >> 24) as u8,
            hi as u8,
            (hi >> 8) as u8,
        ]
    }

    fn tx_reclaim(&mut self) {
        while self.tx_reclaim != self.tx_head {
            let d = self.tx_desc(self.tx_reclaim) as *const TxDesc;
            let status = unsafe { core::ptr::read_volatile(&(*d).status) };
            if TxStatus::from_bits_truncate(status).contains(TxStatus::DD) {
                self.tx_reclaim = (self.tx_reclaim + 1) % TX_RING_N;
            } else {
                break;
            }
        }
    }
}

impl Device for EthDev {
    type RxToken<'a> = EthRx<'a> where Self: 'a;
    type TxToken<'a> = EthTx<'a> where Self: 'a;

    fn receive(&mut self, _ts: Instant) -> Option<(EthRx<'_>, EthTx<'_>)> {
        for _ in 0..RX_RING_N {
            let i = self.rx_next;
            let d = self.rx_desc(i) as *mut RxDesc;
            let status = unsafe { core::ptr::read_volatile(&(*d).status) };
            let st = RxStatus::from_bits_truncate(status);
            if !st.contains(RxStatus::DD) {
                return None;
            }
            let len = unsafe { core::ptr::read_volatile(&(*d).length) } as usize;
            let ptr = (PHYSMAP + self.rx_bufs[i]) as *const u8;
            // the buffer is not handed back to the hardware until the ring
            // tail advances below, so the frame bytes stay valid for the
            // duration of the synchronous poll call
            let frame: &[u8] =
                unsafe { core::slice::from_raw_parts(ptr, len.min(BUF_SIZE)) };
            self.rx_count += 1;
            self.rx_next = (i + 1) % RX_RING_N;
            self.reg_write(REG_RDT, ((self.rx_next + RX_RING_N - 1) % RX_RING_N) as u32);
            if st.contains(RxStatus::EOP) {
                let tx = EthTx { dev: self };
                return Some((EthRx { frame }, tx));
            }
        }
        None
    }

    fn transmit(&mut self, _ts: Instant) -> Option<EthTx<'_>> {
        self.tx_reclaim();
        let in_flight = (self.tx_head + TX_RING_N - self.tx_reclaim) % TX_RING_N;
        if in_flight + 1 >= TX_RING_N {
            return None;
        }
        Some(EthTx { dev: self })
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = 1514;
        caps
    }
}

struct EthRx<'a> {
    frame: &'a [u8],
}

impl RxToken for EthRx<'_> {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(self.frame)
    }
}

struct EthTx<'a> {
    dev: &'a mut EthDev,
}

impl TxToken for EthTx<'_> {
    fn consume<R, F>(mut self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let d = self.dev;
        let i = d.tx_head;
        let ptr = (PHYSMAP + d.tx_bufs[i]) as *mut u8;
        let r = f(unsafe { core::slice::from_raw_parts_mut(ptr, len.min(BUF_SIZE)) });
        let desc = d.tx_desc(i) as *mut TxDesc;
        unsafe {
            core::ptr::write_volatile(&mut (*desc).addr, d.tx_bufs[i]);
            core::ptr::write_volatile(&mut (*desc).length, len.min(BUF_SIZE) as u16);
            core::ptr::write_volatile(&mut (*desc).cso, 0);
            core::ptr::write_volatile(&mut (*desc).cmd, (TxCmd::EOP | TxCmd::IFCS | TxCmd::RS).bits());
            core::ptr::write_volatile(&mut (*desc).status, 0);
            core::ptr::write_volatile(&mut (*desc).css, 0);
            core::ptr::write_volatile(&mut (*desc).special, 0);
        }
        d.tx_head = (i + 1) % TX_RING_N;
        d.tx_count += 1;
        d.reg_write(REG_TDT, d.tx_head as u32);
        r
    }
}

// second allocator: buddy pool over the contiguous DMA block. ring
// descriptors and packet buffers are carved from it by size/alignment
// instead of the general heap, which cannot guarantee physical contiguity.
static DMA_POOL: buddy_system_allocator::LockedHeap<DMA_POOL_ORDERS> =
    buddy_system_allocator::LockedHeap::empty();

#[derive(Clone, Copy)]
pub struct SockEntry {
    h: SocketHandle,
    kind: u8, // 1 tcp, 2 udp, 0 closed tombstone
}

pub struct NetState {
    iface: Interface,
    dev: EthDev,
    sockets: SocketSet<'static>,
    socks: Vec<SockEntry>,
}

static NET: Mutex<Option<NetState>> = Mutex::new(None);
static NET_RX: AtomicU64 = AtomicU64::new(0);
static NET_TX: AtomicU64 = AtomicU64::new(0);
static NET_SOCKS: AtomicU64 = AtomicU64::new(0);

pub fn stats() -> (u64, u64, u64) {
    (
        NET_RX.load(Ordering::Relaxed),
        NET_TX.load(Ordering::Relaxed),
        NET_SOCKS.load(Ordering::Relaxed),
    )
}

fn now_ms() -> u64 {
    crate::dev::legacy::uptime_ms()
}

fn pci_find(vendor: u32, device: u32) -> Option<u64> {
    for bus in 0..8u32 {
        for slot in 0..32u32 {
            let addr = (1u32 << 31) | (bus << 16) | (slot << 11);
            outl(PCI_CONFIG_ADDR, addr);
            let v = inl(PCI_CONFIG_DATA);
            if v & 0xFFFF == 0xFFFF || v & 0xFFFF != vendor {
                continue;
            }
            if (v >> 16) & 0xFFFF != device {
                continue;
            }
            // the firmware may leave the card without bus mastering: DMA
            // silently never happens until we enable it ourselves
            outl(PCI_CONFIG_ADDR, addr | 0x04);
            let cmd = inl(PCI_CONFIG_DATA);
            outl(
                PCI_CONFIG_DATA,
                cmd | PCI_CMD_IO | PCI_CMD_MEM | PCI_CMD_MASTER,
            );
            outl(PCI_CONFIG_ADDR, addr | 0x10);
            let bar = inl(PCI_CONFIG_DATA);
            if bar & 0x1 == 1 || bar == 0 {
                return None; // io-port BAR or nothing usable
            }
            return Some((bar & 0xFFFF_FFF0) as u64);
        }
    }
    None
}

fn dma_alloc(size: usize) -> u64 {
    let layout = match core::alloc::Layout::from_size_align(size, size.max(512)) {
        Ok(l) => l,
        Err(_) => return 0,
    };
    match DMA_POOL.lock().alloc(layout) {
        Ok(p) => p.as_ptr() as u64,
        Err(_) => 0,
    }
}

pub fn init() -> bool {
    let bar = match pci_find(E1000_VENDOR, E1000_DEVICE) {
        Some(b) => b,
        None => {
            log!("net: no e1000 on pci");
            return false;
        }
    };
    // one contiguous physical block for all DMA memory
    let base = match crate::frame::mem::FRAMES.lock().alloc_contig(DMA_FRAMES) {
        Some(p) => p,
        None => return false,
    };
    log!("net: dma base {:#x} frames {}", base, DMA_FRAMES);
    unsafe {
        DMA_POOL
            .lock()
            .init((PHYSMAP + base) as usize, DMA_BYTES)
    };
    let rx_ring = dma_alloc(RX_RING_N * 16);
    let tx_ring = dma_alloc(TX_RING_N * 16);
    if rx_ring == 0 || tx_ring == 0 {
        log!("net: no dma for rings");
        return false;
    }
    let mut dev = EthDev {
        mmio: bar,
        rx_ring: 0,
        tx_ring: 0,
        rx_bufs: [0; RX_RING_N],
        tx_bufs: [0; TX_RING_N],
        rx_next: 0,
        tx_head: 0,
        tx_reclaim: 0,
        rx_count: 0,
        tx_count: 0,
    };
    dev.rx_ring = rx_ring - PHYSMAP;
    dev.tx_ring = tx_ring - PHYSMAP;
    for i in 0..RX_RING_N {
        let b = dma_alloc(BUF_SIZE);
        if b == 0 {
            return false;
        }
        dev.rx_bufs[i] = b - PHYSMAP;
    }
    for i in 0..TX_RING_N {
        let b = dma_alloc(BUF_SIZE);
        if b == 0 {
            log!("net: no dma for buffers");
            return false;
        }
        dev.tx_bufs[i] = b - PHYSMAP;
    }
    // reset the controller and turn interrupts off: the driver polls
    dev.reg_write(REG_CTRL, Ctrl::RST.bits());
    let t0 = now_ms();
    while dev.reg_read(REG_CTRL) & (1 << 26) != 0 {
        if now_ms() - t0 > 100 {
            break;
        }
    }
    dev.reg_write(REG_CTRL, Ctrl::SLU.bits());
    dev.reg_write(REG_IMC, 0xFFFF_FFFF);
    // RX: ring of 32 descriptors with pre-posted 2KB buffers
    dev.reg_write(REG_RDBAL, dev.rx_ring as u32);
    dev.reg_write(REG_RDBAH, (dev.rx_ring >> 32) as u32);
    dev.reg_write(REG_RDLEN, (RX_RING_N * 16) as u32);
    dev.reg_write(REG_RDH, 0);
    dev.reg_write(REG_RDT, (RX_RING_N - 1) as u32);
    for i in 0..RX_RING_N {
        let d = dev.rx_desc(i) as *mut RxDesc;
        unsafe {
            core::ptr::write_volatile(&mut (*d).addr, dev.rx_bufs[i]);
            core::ptr::write_volatile(&mut (*d).status, 0);
            core::ptr::write_volatile(&mut (*d).length, 0);
        }
    }
    dev.reg_write(
        REG_RCTL,
        (RCtl::EN | RCtl::UPE | RCtl::MPE | RCtl::BAM).bits(),
    );
    // TX: same, descriptors written on demand
    dev.reg_write(REG_TDBAL, dev.tx_ring as u32);
    dev.reg_write(REG_TDBAH, (dev.tx_ring >> 32) as u32);
    dev.reg_write(REG_TDLEN, (TX_RING_N * 16) as u32);
    dev.reg_write(REG_TDH, 0);
    dev.reg_write(REG_TDT, 0);
    dev.reg_write(REG_TCTL, (TCtl::EN | TCtl::PSP | TCtl::CT).bits());
    let mac = dev.mac();
    let mut iface = Interface::new(
        Config::new(HardwareAddress::Ethernet(EthernetAddress(mac))),
        &mut dev,
        Instant::from_millis(0),
    );
    iface.update_ip_addrs(|a| {
        let _ = a.push(IpCidr::new(IpAddress::Ipv4(Ipv4Address::new(10, 0, 2, 15)), 24));
    });
    let _ = iface
        .routes_mut()
        .add_default_ipv4_route(Ipv4Address::new(10, 0, 2, 2));
    *NET.lock() = Some(NetState {
        iface,
        dev,
        sockets: SocketSet::new(Vec::new()),
        socks: Vec::new(),
    });
    log!(
        "net: e1000 dev0 eth {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} ip 10.0.2.15/24 gw 10.0.2.2",
        mac[0],
        mac[1],
        mac[2],
        mac[3],
        mac[4],
        mac[5]
    );
    true
}

fn net_poll(n: &mut NetState) {
    let ts = Instant::from_millis(now_ms() as i64);
    let before_rx = n.dev.rx_count;
    let before_tx = n.dev.tx_count;
    n.iface.poll(ts, &mut n.dev, &mut n.sockets);
    if n.dev.rx_count != before_rx {
        NET_RX.fetch_add(n.dev.rx_count - before_rx, Ordering::Relaxed);
    }
    if n.dev.tx_count != before_tx {
        NET_TX.fetch_add(n.dev.tx_count - before_tx, Ordering::Relaxed);
    }
}

fn get_entry(n: &NetState, id: u64) -> Option<SockEntry> {
    n.socks.get(id as usize).copied()
}

// kind: 1 = TCP, 2 = UDP; udp binds (0.0.0.0, port) when port != 0.
// returns socket id or -1
pub fn socket_open(kind: u64, port: u16) -> i64 {
    let mut g = NET.lock();
    let n = match g.as_mut() {
        Some(n) => n,
        None => return -1,
    };
    let h = match kind {
        1 => {
            let rx = tcp::SocketBuffer::new(alloc::vec![0u8; 8192]);
            let tx = tcp::SocketBuffer::new(alloc::vec![0u8; 8192]);
            n.sockets.add(tcp::Socket::new(rx, tx))
        }
        2 => {
            let rx = udp::PacketBuffer::new(
                alloc::vec![udp::PacketMetadata::EMPTY; 8],
                alloc::vec![0u8; 8192],
            );
            let tx = udp::PacketBuffer::new(
                alloc::vec![udp::PacketMetadata::EMPTY; 8],
                alloc::vec![0u8; 8192],
            );
            n.sockets.add(udp::Socket::new(rx, tx))
        }
        _ => return -1,
    };
    let id = n.socks.len() as i64;
    n.socks.push(SockEntry { h, kind: kind as u8 });
    if kind == 2 {
        // udp: bind right away - an explicit port makes the guest a server
        let local = if port != 0 {
            port
        } else {
            (49152 + id as u16)
        };
        let _ = n.sockets.get_mut::<udp::Socket>(h).bind((
            IpAddress::Ipv4(Ipv4Address::UNSPECIFIED),
            local,
        ));
    }
    NET_SOCKS.store(n.socks.iter().filter(|e| e.kind != 0).count() as u64, Ordering::Relaxed);
    id
}

pub fn sock_close(id: u64) {
    let mut g = NET.lock();
    let n = match g.as_mut() {
        Some(n) => n,
        None => return,
    };
    let e = match get_entry(n, id) {
        Some(e) if e.kind != 0 => e,
        _ => return,
    };
    match e.kind {
        1 => n.sockets.get_mut::<tcp::Socket>(e.h).abort(),
        2 => n.sockets.get_mut::<udp::Socket>(e.h).close(),
        _ => {}
    }
    n.sockets.remove(e.h);
    if let Some(s) = n.socks.get_mut(id as usize) {
        s.kind = 0;
    }
    NET_SOCKS.store(n.socks.iter().filter(|x| x.kind != 0).count() as u64, Ordering::Relaxed);
}

// TCP connect with a bounded in-kernel handshake wait. ip is host order
// packed (10.0.2.2 = 0x0A000202)
pub fn sock_connect(id: u64, ip: u32, port: u16) -> i64 {
    crate::log!("net: sock_connect id={} pid={}", id, crate::proc::current_id());
    let mut g = NET.lock();
    let n = match g.as_mut() {
        Some(n) => n,
        None => return -1,
    };
    let e = match get_entry(n, id) {
        Some(e) if e.kind == 1 => e,
        _ => return -1,
    };
    let remote = IpAddress::Ipv4(Ipv4Address::from_octets(ip.to_be_bytes()));
    {
        let sock = n.sockets.get_mut::<tcp::Socket>(e.h);
        if sock.is_open() {
            return -1;
        }
        let cx = n.iface.context();
        if sock.connect(cx, (remote, port), 49152 + id as u16).is_err() {
            return -1;
        }
    }
    let t0 = now_ms();
    // each iteration runs a full iface.poll - thousands of instructions -
    // so the spin cap is small; ticks may not advance during syscalls
    // (interrupts are off), which is why the cap is iteration-based
    let mut iters = 0u64;
    loop {
        net_poll(n);
        iters += 1;
        match n.sockets.get::<tcp::Socket>(e.h).state() {
            tcp::State::Established => return 0,
            tcp::State::Closed => return -1,
            _ => {}
        }
        if iters > 8000 {
            log!(
                "net: connect spin cap iters={} t={} rx={} tx={}",
                iters,
                now_ms() - t0,
                n.dev.rx_count,
                n.dev.tx_count
            );
            n.sockets.get_mut::<tcp::Socket>(e.h).abort();
            return -1;
        }
        core::hint::spin_loop();
    }
}

// poll readiness for the SYS_POLL path: fresh data waiting on the socket
pub fn sock_ready(id: u64) -> bool {
    let mut g = NET.lock();
    let n = match g.as_mut() {
        Some(n) => n,
        None => return false,
    };
    let e = match get_entry(n, id) {
        Some(e) if e.kind != 0 => e,
        _ => return false,
    };
    net_poll(n);
    match e.kind {
        1 => n.sockets.get::<tcp::Socket>(e.h).can_recv(),
        2 => n.sockets.get::<udp::Socket>(e.h).can_recv(),
        _ => false,
    }
}

pub fn sock_send(id: u64, data: &[u8], ip: u32, port: u16) -> i64 {
    let mut g = NET.lock();
    let n = match g.as_mut() {
        Some(n) => n,
        None => return -1,
    };
    let e = match get_entry(n, id) {
        Some(e) if e.kind != 0 => e,
        _ => return -1,
    };
    let remote = IpAddress::Ipv4(Ipv4Address::from_octets(ip.to_be_bytes()));
    let t0 = now_ms();
    match e.kind {
        1 => {
            let mut sent = 0usize;
            let mut polls = 0u64;
            loop {
                let sock = n.sockets.get_mut::<tcp::Socket>(e.h);
                if !sock.can_send() {
                    return -1;
                }
                match sock.send_slice(&data[sent..]) {
                    Ok(k) if k > 0 => sent += k,
                    _ => {}
                }
                net_poll(n);
                polls += 1;
                if sent == data.len() {
                    return sent as i64;
                }
                if polls > 8000 {
                    log!("net: send spin cap");
                    return -1;
                }
            }
        }
        2 => {
            let sock = n.sockets.get_mut::<udp::Socket>(e.h);
            match sock.send_slice(data, (remote, port)) {
                Ok(()) => {
                    net_poll(n);
                    log!("net: udp queued tx={}", n.dev.tx_count);
                    data.len() as i64
                }
                Err(_) => {
                    log!("net: udp send err");
                    -1
                }
            }
        }
        _ => -1,
    }
}

// returns bytes read, 0 on EOF, -1 on timeout/error. for udp, the
// sender's endpoint is written back through src (ip big-endian packed +
// port) so the caller can reply
pub fn sock_recv(id: u64, buf: &mut [u8], src: Option<(&mut u32, &mut u16)>) -> i64 {
    let mut g = NET.lock();
    let n = match g.as_mut() {
        Some(n) => n,
        None => return -1,
    };
    let e = match get_entry(n, id) {
        Some(e) if e.kind != 0 => e,
        _ => return -1,
    };
    let t0 = now_ms();
    let mut iters = 0u64;
    loop {
        net_poll(n);
        iters += 1;
        match e.kind {
            1 => {
                let sock = n.sockets.get_mut::<tcp::Socket>(e.h);
                if !sock.may_recv() {
                    return 0; // eof / closed
                }
                if sock.can_recv() {
                    return match sock.recv_slice(buf) {
                        Ok(k) => k as i64,
                        Err(_) => -1,
                    };
                }
            }
            2 => {
                let sock = n.sockets.get_mut::<udp::Socket>(e.h);
                if sock.is_open() {
                    let got = match sock.recv_slice(buf) {
                        Ok((k, meta)) => {
                            let (a, p) = match meta.endpoint.addr {
                                IpAddress::Ipv4(v) => {
                                    (u32::from_be_bytes(v.octets()), meta.endpoint.port)
                                }
                                _ => (0, 0),
                            };
                            Some((k, a, p))
                        }
                        Err(_) => None,
                    };
                    if let Some((k, a, p)) = got {
                        if let Some((ip, port)) = src {
                            *ip = a;
                            *port = p;
                        }
                        return k as i64;
                    }
                }
            }
            _ => return -1,
        }
        if iters > 8000 {
            log!("net: recv spin cap");
            return -1;
        }
        core::hint::spin_loop();
    }
}
