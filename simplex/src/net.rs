// network stack: e1000 NIC driver over PCI, smoltcp for ARP/IPv4/UDP/TCP,
// sockets exposed as file descriptors. the device is polling-only (no
// IRQ): every iface.poll() runs under the net lock, and socket syscalls
// that need to wait park the task with State::BlockedNet - the scheduler
// idle path pumps the queue after each poll, completing parked syscalls
// through the pipe-style set_rax handshake. DMA memory (rings and packet
// buffers) comes from a physically contiguous frame block managed by a
// second allocator - buddy_system_allocator - so descriptors never
// straddle a physical page boundary.
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use spin::Mutex;

use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{ChecksumCapabilities, Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::icmp;
use smoltcp::socket::tcp;
use smoltcp::socket::udp;
use smoltcp::time::Instant;
use smoltcp::wire::{
    EthernetAddress, HardwareAddress, Icmpv4Packet, Icmpv4Repr, IpAddress, IpCidr, Ipv4Address,
};

// icmp echo payload cap: a packet must fit the 2KB dma buffer with its
// 8-byte header and eth/ip overhead
const ICMP_PAYLOAD_MAX: u64 = 1024;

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
const REG_ICR: u64 = 0x00C0;
const REG_IMS: u64 = 0x00D0;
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

// receive timer interrupt: rxt0 asserts on every delivered packet batch,
// rxdmt0 is kept off so bursts do not spam the pic
const IMS_RXT0: u32 = 1 << 7;

const RX_RING_N: usize = 32;
const TX_RING_N: usize = 32;
const BUF_SIZE: usize = 2048;
// wall-clock cap for parked socket syscalls; the idle pump runs on every
// timer tick, a single slirp echo round trip needs at most a few
const NET_WAIT_MS: u64 = 5000;
// smoltcp socket buffers are 8KB, no recv or send chunk can exceed that
const RX_CHUNK: u64 = 8192;
const SEND_CHUNK: u64 = 8192;
// the syscall-level error encoding the pump delivers to parked tasks
const NET_ERR: u64 = u64::MAX;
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
    dma_base: u64,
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
            // a ring entry corrupted by a stray dma write must never be
            // parsed: the whole ring and buffer pool live inside the one
            // contig block that starts at rx_ring, so anything outside it
            // is corruption - drop the frame, advance the tail, move on
            let buf = self.rx_bufs[i];
            // the buddy hands chunks out top-down, so buffers may sit below
            // the ring: validate against the whole contig block, plus the
            // 2k alignment every real buffer carries. an entry that is
            // outside the block or unaligned is corruption (a data word
            // read as a pointer) - parse would run off into arbitrary
            // memory, so drop the frame, advance the tail, move on
            if buf < self.dma_base
                || buf >= self.dma_base + DMA_FRAMES * 4096
                || buf & (BUF_SIZE as u64 - 1) != 0
            {
                let n = RX_GUARD_DROPS.fetch_add(1, Ordering::Relaxed);
                if n < 8 {
                    log!(
                        "net: rx guard drop {} i={} buf={:#x} ring={:#x}",
                        n,
                        i,
                        buf,
                        self.rx_ring
                    );
                }
                self.rx_count += 1;
                self.rx_next = (i + 1) % RX_RING_N;
                self.reg_write(REG_RDT, ((self.rx_next + RX_RING_N - 1) % RX_RING_N) as u32);
                continue;
            }
            let ptr = (PHYSMAP + buf) as *const u8;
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
    kind: u8, // 1 tcp, 2 udp, 3 icmp, 0 closed tombstone
    ident: u16,
    seq: u16,
}

// a parked socket syscall: the idle pump completes it by doing the
// socket work on the task's behalf and delivering the result through
// proc::net_wake, mirroring how pipes complete blocked readers
#[derive(Clone, Copy)]
struct NetWait {
    tid: u64,
    slot: usize,
    sock: u64,
    kind: u8, // 1 connect, 2 send, 3 recv
    deadline: u64,
    total: u64,
    ip_out: u64,
    port_out: u64,
}

pub struct NetState {
    iface: Interface,
    dev: EthDev,
    sockets: SocketSet<'static>,
    socks: Vec<SockEntry>,
    waiters: Vec<NetWait>,
}

static NET: Mutex<Option<NetState>> = Mutex::new(None);
// irq plumbing the interrupt handler touches without the net mutex: the
// device keeps intx asserted until the icr bits are written back clear,
// so the handler must reach the registers even when a syscall holds NET
static NET_BAR: AtomicU64 = AtomicU64::new(0);
static NET_IRQ_LINE: AtomicU64 = AtomicU64::new(u64::MAX);
static RX_GUARD_DROPS: AtomicU64 = AtomicU64::new(0);
static NET_RX: AtomicU64 = AtomicU64::new(0);
static NET_TX: AtomicU64 = AtomicU64::new(0);
static NET_SOCKS: AtomicU64 = AtomicU64::new(0);

// interrupt context: clear pending causes so intx deasserts, then eoi.
// no scheduler or net-state work here - the hlt idle loop exits on this
// interrupt and the idle hook pumps the parked syscalls in task context
pub fn irq_ack() {
    let line = NET_IRQ_LINE.load(Ordering::Relaxed);
    if line == u64::MAX {
        return;
    }
    let bar = NET_BAR.load(Ordering::Relaxed);
    if bar != 0 {
        let icr = unsafe { ((PHYSMAP + bar + REG_ICR) as *const u32).read_volatile() };
        if icr != 0 {
            unsafe {
                ((PHYSMAP + bar + REG_ICR) as *mut u32).write_volatile(icr);
            }
        }
    }
    crate::dev::legacy::eoi_irq(line as u8);
}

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

fn pci_find(vendor: u32, device: u32) -> Option<(u64, u8, u8)> {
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
            // interrupt line and pin come as a dword at 0x3c
            outl(PCI_CONFIG_ADDR, addr | 0x3C);
            let li = inl(PCI_CONFIG_DATA);
            return Some((
                (bar & 0xFFFF_FFF0) as u64,
                (li & 0xFF) as u8,
                ((li >> 8) & 0xFF) as u8,
            ));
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
    let (bar, irq_line, irq_pin) = match pci_find(E1000_VENDOR, E1000_DEVICE) {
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
        dma_base: base,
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
        waiters: Vec::new(),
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
    // intx interrupt path: install the idt entry for the line the firmware
    // picked, unmask it in the pic, then let the card raise rxt0. the
    // polling pump stays as the fallback and does the actual descriptor work
    if irq_pin != 0 && irq_line < 16 {
        NET_BAR.store(bar, Ordering::Relaxed);
        NET_IRQ_LINE.store(irq_line as u64, Ordering::Relaxed);
        crate::frame::net_irq_install(irq_line);
        crate::dev::legacy::unmask_irq(irq_line);
        if let Some(n) = NET.lock().as_mut() {
            n.dev.reg_write(REG_IMS, IMS_RXT0);
        }
        log!("net: irq {} enabled rxt0", irq_line);
    } else {
        log!("net: no pci intx, polling only");
    }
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

// kind: 1 = TCP, 2 = UDP, 3 = ICMP echo. udp binds the bare port when
// port != 0 (wildcard listen); icmp binds the ident field (port), ping
// passes its pid. returns socket id or -1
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
        3 => {
            let rx = icmp::PacketBuffer::new(
                alloc::vec![icmp::PacketMetadata::EMPTY; 8],
                alloc::vec![0u8; 2048],
            );
            let tx = icmp::PacketBuffer::new(
                alloc::vec![icmp::PacketMetadata::EMPTY; 8],
                alloc::vec![0u8; 2048],
            );
            n.sockets.add(icmp::Socket::new(rx, tx))
        }
        _ => return -1,
    };
    let id = n.socks.len() as i64;
    let mut entry = SockEntry {
        h,
        kind: kind as u8,
        ident: 0,
        seq: 0,
    };
    if kind == 3 {
        entry.ident = if port != 0 {
            port
        } else {
            0x4000u16.wrapping_add(id as u16)
        };
        let _ = n
            .sockets
            .get_mut::<icmp::Socket>(h)
            .bind(icmp::Endpoint::Ident(entry.ident));
    }
    n.socks.push(entry);
    if kind == 2 {
        // udp: bind right away - an explicit port makes the guest a server.
        // binding the bare port is the wildcard listen: a bind of
        // 0.0.0.0 is a literal address in smoltcp 0.14 and would only
        // match datagrams addressed to 0.0.0.0
        let local = if port != 0 {
            port
        } else {
            (49152 + id as u16)
        };
        let _ = n.sockets.get_mut::<udp::Socket>(h).bind(local);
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

// TCP connect: issue the handshake under the lock, then park the task
// with State::BlockedNet - the pump completes it once the state leaves
// SynSent (or the deadline expires). ip is host order packed
// (10.0.2.2 = 0x0A000202)
pub fn sock_connect(id: u64, ip: u32, port: u16) -> u64 {
    let remote = IpAddress::Ipv4(Ipv4Address::from_octets(ip.to_be_bytes()));
    {
        let mut g = NET.lock();
        let n = match g.as_mut() {
            Some(n) => n,
            None => return NET_ERR,
        };
        let e = match get_entry(n, id) {
            Some(e) if e.kind == 1 => e,
            _ => return NET_ERR,
        };
        let sock = n.sockets.get_mut::<tcp::Socket>(e.h);
        if sock.is_open() {
            return NET_ERR;
        }
        let cx = n.iface.context();
        if sock.connect(cx, (remote, port), 49152 + id as u16).is_err() {
            return NET_ERR;
        }
        net_poll(n);
    }
    loop {
        let st = {
            let mut g = NET.lock();
            let n = match g.as_mut() {
                Some(n) => n,
                None => return NET_ERR,
            };
            net_poll(n);
            let e = match get_entry(n, id) {
                Some(e) if e.kind == 1 => e,
                _ => return NET_ERR,
            };
            n.sockets.get::<tcp::Socket>(e.h).state()
        };
        match st {
            tcp::State::Established => {
                pump();
                return 0;
            }
            tcp::State::Closed => {
                pump();
                return NET_ERR;
            }
            _ => {}
        }
        if !park_wait(id, 1, 0, 0, 0, 0, 0, 0) {
            continue;
        }
        loop {
            crate::proc::schedule_switch();
        }
    }
}

// poll readiness for the SYS_POLL path: fresh data waiting on the socket,
// or a closed receive half so the read sees EOF
pub fn sock_ready(id: u64) -> bool {
    let ready = {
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
            1 => {
                let sock = n.sockets.get::<tcp::Socket>(e.h);
                sock.can_recv() || !sock.may_recv()
            }
            2 => n.sockets.get::<udp::Socket>(e.h).can_recv(),
            3 => n.sockets.get::<icmp::Socket>(e.h).can_recv(),
            _ => false,
        }
    };
    pump();
    ready
}

// TCP send queues what fits and parks until ACKs free buffer space (the
// pump re-reads the remaining bytes from the task's user buffer);
// UDP is single-shot
pub fn sock_send(id: u64, ptr: u64, len: u64, ip: u32, port: u16) -> u64 {
    let remote = IpAddress::Ipv4(Ipv4Address::from_octets(ip.to_be_bytes()));
    let kind = {
        let mut g = NET.lock();
        let n = match g.as_mut() {
            Some(n) => n,
            None => return NET_ERR,
        };
        match get_entry(n, id) {
            Some(e) if e.kind != 0 => e.kind,
            _ => return NET_ERR,
        }
    };
    match kind {
        1 => {
            let mut sent = 0u64;
            loop {
                let chunk = match crate::proc::uread_fill(
                    ptr + sent,
                    (len - sent).min(SEND_CHUNK) as usize,
                ) {
                    Some(c) => c,
                    None => return NET_ERR,
                };
                let full = {
                    let mut g = NET.lock();
                    let n = match g.as_mut() {
                        Some(n) => n,
                        None => return NET_ERR,
                    };
                    let e = match get_entry(n, id) {
                        Some(e) if e.kind == 1 => e,
                        _ => return NET_ERR,
                    };
                    let sock = n.sockets.get_mut::<tcp::Socket>(e.h);
                    if !sock.may_send() {
                        return NET_ERR;
                    }
                    let k = match sock.send_slice(&chunk) {
                        Ok(k) => k,
                        Err(_) => 0,
                    };
                    sent += k as u64;
                    net_poll(n);
                    sent == len
                };
                if full {
                    pump();
                    return sent;
                }
                if !park_wait(id, 2, ptr + sent, len - sent, sent, len, 0, 0) {
                    continue;
                }
                loop {
                    crate::proc::schedule_switch();
                }
            }
        }
        2 => {
            let data = match crate::proc::uread_fill(ptr, len as usize) {
                Some(d) => d,
                None => return NET_ERR,
            };
            let ok = {
                let mut g = NET.lock();
                let n = match g.as_mut() {
                    Some(n) => n,
                    None => return NET_ERR,
                };
                let e = match get_entry(n, id) {
                    Some(e) if e.kind == 2 => e,
                    _ => return NET_ERR,
                };
                let sock = n.sockets.get_mut::<udp::Socket>(e.h);
                let sent = sock.send_slice(&data, (remote, port)).is_ok();
                net_poll(n);
                sent
            };
            pump();
            if ok {
                len
            } else {
                NET_ERR
            }
        }
        3 => {
            if len == 0 || len > ICMP_PAYLOAD_MAX {
                return NET_ERR;
            }
            let data = match crate::proc::uread_fill(ptr, len as usize) {
                Some(d) => d,
                None => return NET_ERR,
            };
            // one echo request per sendto: ident is fixed at bind, the
            // sequence advances per packet so the reply matches the call
            let ok = {
                let mut g = NET.lock();
                let n = match g.as_mut() {
                    Some(n) => n,
                    None => return NET_ERR,
                };
                let e = match get_entry(n, id) {
                    Some(e) if e.kind == 3 => e,
                    _ => return NET_ERR,
                };
                let seq = e.seq.wrapping_add(1);
                let mut buf = alloc::vec![0u8; 8 + data.len()];
                Icmpv4Repr::EchoRequest {
                    ident: e.ident,
                    seq_no: seq,
                    data: &data,
                }
                .emit(
                    &mut Icmpv4Packet::new_unchecked(&mut buf),
                    &ChecksumCapabilities::ignored(),
                );
                let sock = n.sockets.get_mut::<icmp::Socket>(e.h);
                let sent = sock.send_slice(&buf, remote).is_ok();
                net_poll(n);
                if sent {
                    if let Some(s) = n.socks.get_mut(id as usize) {
                        s.seq = seq;
                    }
                }
                sent
            };
            pump();
            if ok {
                len
            } else {
                NET_ERR
            }
        }
        _ => NET_ERR,
    }
}

// returns bytes read, 0 on EOF, NET_ERR on timeout/error; for udp the
// sender's endpoint is written back through ip_out/port_out so the caller
// can reply, for icmp the reply's seq goes to port_out. a task with
// nothing to read parks as State::BlockedNet and the pump completes it,
// writing the data into the task's user buffer
enum RecvStep {
    Done(u64),
    Data(Vec<u8>, Option<(u32, u16)>),
    Wait,
}

// pull one echo reply out of a received icmp message: (seq, sender ip);
// anything that is not a reply for this socket's ident is dropped so
// stray packets never surface in recv
fn icmp_take(buf: &[u8], e: SockEntry) -> Option<(u16, &[u8])> {
    let p = Icmpv4Packet::new_checked(buf).ok()?;
    let r = Icmpv4Repr::parse(&p, &ChecksumCapabilities::default()).ok()?;
    match r {
        Icmpv4Repr::EchoReply { ident, seq_no, data } if ident == e.ident => {
            Some((seq_no, data))
        }
        _ => None,
    }
}

fn ip_be(a: IpAddress) -> u32 {
    match a {
        IpAddress::Ipv4(v) => u32::from_be_bytes(v.octets()),
        _ => 0,
    }
}

pub fn sock_recv(id: u64, ptr: u64, cap: u64, ip_out: u64, port_out: u64) -> u64 {
    loop {
        let step = {
            let mut g = NET.lock();
            let n = match g.as_mut() {
                Some(n) => n,
                None => return NET_ERR,
            };
            net_poll(n);
            let e = match get_entry(n, id) {
                Some(e) if e.kind != 0 => e,
                _ => return NET_ERR,
            };
            match e.kind {
                1 => {
                    let sock = n.sockets.get_mut::<tcp::Socket>(e.h);
                    if !sock.may_recv() {
                        RecvStep::Done(0)
                    } else if sock.can_recv() {
                        let mut tmp = alloc::vec![0u8; cap.min(RX_CHUNK) as usize];
                        let k = sock.recv_slice(&mut tmp).unwrap_or(0);
                        if k > 0 {
                            RecvStep::Data(tmp[..k].to_vec(), None)
                        } else {
                            RecvStep::Wait
                        }
                    } else {
                        RecvStep::Wait
                    }
                }
                2 => {
                    let sock = n.sockets.get_mut::<udp::Socket>(e.h);
                    if !sock.is_open() {
                        RecvStep::Wait
                    } else {
                        let mut tmp = alloc::vec![0u8; cap.min(RX_CHUNK) as usize];
                        match sock.recv_slice(&mut tmp) {
                            Ok((k, meta)) if k > 0 => {
                                let ep = match meta.endpoint.addr {
                                    IpAddress::Ipv4(v) => {
                                        Some((u32::from_be_bytes(v.octets()), meta.endpoint.port))
                                    }
                                    _ => Some((0, 0)),
                                };
                                RecvStep::Data(tmp[..k].to_vec(), ep)
                            }
                            _ => RecvStep::Wait,
                        }
                    }
                }
                3 => {
                    let sock = n.sockets.get_mut::<icmp::Socket>(e.h);
                    if !sock.can_recv() {
                        RecvStep::Wait
                    } else {
                        match sock.recv() {
                            Ok((buf, src)) => match icmp_take(buf, e) {
                                Some((seq, data)) => {
                                    let take = data.len().min(cap as usize);
                                    RecvStep::Data(
                                        data[..take].to_vec(),
                                        Some((ip_be(src), seq)),
                                    )
                                }
                                None => RecvStep::Wait,
                            },
                            Err(_) => RecvStep::Wait,
                        }
                    }
                }
                _ => RecvStep::Done(NET_ERR),
            }
        };
        match step {
            RecvStep::Done(r) => {
                pump();
                return r;
            }
            RecvStep::Data(data, ep) => {
                if crate::proc::uwrite_fill(ptr, &data).is_none() {
                    return NET_ERR;
                }
                if let Some((a, p)) = ep {
                    if ip_out != 0 {
                        let _ = crate::proc::uwrite_fill(ip_out, &a.to_be_bytes());
                    }
                    if port_out != 0 {
                        let _ = crate::proc::uwrite_fill(port_out, &p.to_be_bytes());
                    }
                }
                pump();
                return data.len() as u64;
            }
            RecvStep::Wait => {
                if !park_wait(id, 3, ptr, cap, 0, 0, ip_out, port_out) {
                    continue;
                }
                loop {
                    crate::proc::schedule_switch();
                }
            }
        }
    }
}

// register the current task as a waiter on socket id; false means the
// socket turned actionable during registration, so the caller re-checks
fn park_wait(
    id: u64,
    kind: u8,
    ptr: u64,
    cap: u64,
    done: u64,
    total: u64,
    ip_out: u64,
    port_out: u64,
) -> bool {
    let slot = match crate::proc::net_cur_slot() {
        Some(s) => s,
        None => return false,
    };
    crate::proc::net_block(slot, id, ptr, cap, done);
    let mut g = NET.lock();
    let n = match g.as_mut() {
        Some(n) => n,
        None => return false,
    };
    net_poll(n);
    let w = NetWait {
        tid: crate::proc::current_id_raw(),
        slot,
        sock: id,
        kind,
        deadline: now_ms() + NET_WAIT_MS,
        total,
        ip_out,
        port_out,
    };
    n.waiters.retain(|x| x.tid != w.tid);
    if wait_status(n, &w) != 0 {
        drop(g);
        crate::proc::net_unblock(slot);
        return false;
    }
    n.waiters.push(w);
    true
}

// 0 = keep waiting, 1 = actionable, 2 = deadline passed, 3 = socket gone
fn wait_status(n: &NetState, w: &NetWait) -> u8 {
    let e = match get_entry(n, w.sock) {
        Some(e) if e.kind != 0 => e,
        _ => return 3,
    };
    if now_ms() >= w.deadline {
        return 2;
    }
    match (w.kind, e.kind) {
        (1, 1) => {
            let st = n.sockets.get::<tcp::Socket>(e.h).state();
            if matches!(st, tcp::State::Established | tcp::State::Closed) {
                1
            } else {
                0
            }
        }
        (2, 1) => {
            let sock = n.sockets.get::<tcp::Socket>(e.h);
            if !sock.may_send() || sock.can_send() {
                1
            } else {
                0
            }
        }
        (3, 1) => {
            let sock = n.sockets.get::<tcp::Socket>(e.h);
            if sock.can_recv() || !sock.may_recv() {
                1
            } else {
                0
            }
        }
        (3, 2) => {
            if n.sockets.get::<udp::Socket>(e.h).can_recv() {
                1
            } else {
                0
            }
        }
        (3, 3) => {
            if n.sockets.get::<icmp::Socket>(e.h).can_recv() {
                1
            } else {
                0
            }
        }
        _ => 3,
    }
}

// drive one parked syscall forward: do the socket work on the parked
// task's behalf, write the data into its user buffer and deliver the
// result through proc::net_wake (pipe-style completion)
fn complete_one() -> bool {
    // try_lock, never lock: a tick can preempt this idle-path pump and
    // re-enter schedule_switch, which calls pump again on the same cpu -
    // a blocking lock there would self-deadlock on the net mutex
    let (w, st) = {
        let mut g = match NET.try_lock() {
            Some(g) => g,
            None => return false,
        };
        let n = match g.as_mut() {
            Some(n) => n,
            None => return false,
        };
        net_poll(n);
        let idx = match n.waiters.iter().position(|x| wait_status(n, x) != 0) {
            Some(i) => i,
            None => return false,
        };
        let st = wait_status(n, &n.waiters[idx]);
        (n.waiters.remove(idx), st)
    };
    if st == 3 {
        crate::proc::net_wake(w.slot, w.tid, NET_ERR);
        return true;
    }
    if st == 2 {
        match w.kind {
            1 => {
                let mut g = NET.lock();
                if let Some(n) = g.as_mut() {
                    if let Some(e) = get_entry(n, w.sock) {
                        n.sockets.get_mut::<tcp::Socket>(e.h).abort();
                    }
                }
            }
            2 => {
                if let Some((_, _, done)) = crate::proc::net_io(w.slot, w.tid) {
                    crate::proc::net_wake(w.slot, w.tid, if done > 0 { done } else { NET_ERR });
                    return true;
                }
            }
            _ => {}
        }
        crate::proc::net_wake(w.slot, w.tid, NET_ERR);
        return true;
    }
    match w.kind {
        1 => {
            let est = {
                let mut g = NET.lock();
                let n = match g.as_mut() {
                    Some(n) => n,
                    None => return false,
                };
                let e = match get_entry(n, w.sock) {
                    Some(e) if e.kind == 1 => e,
                    _ => return false,
                };
                matches!(
                    n.sockets.get::<tcp::Socket>(e.h).state(),
                    tcp::State::Established
                )
            };
            crate::proc::net_wake(w.slot, w.tid, if est { 0 } else { NET_ERR });
            true
        }
        2 => {
            let (ptr, cap, done) = match crate::proc::net_io(w.slot, w.tid) {
                Some(v) => v,
                None => return true,
            };
            let k = {
                let mut g = NET.lock();
                let n = match g.as_mut() {
                    Some(n) => n,
                    None => return false,
                };
                let e = match get_entry(n, w.sock) {
                    Some(e) if e.kind == 1 => e,
                    _ => return false,
                };
                let sock = n.sockets.get_mut::<tcp::Socket>(e.h);
                if !sock.may_send() {
                    crate::proc::net_wake(w.slot, w.tid, NET_ERR);
                    return true;
                }
                let m = cap.min(SEND_CHUNK);
                let chunk = match crate::proc::uread_fill_in(w.slot, ptr, m as usize) {
                    Some(c) => c,
                    None => {
                        crate::proc::net_wake(w.slot, w.tid, NET_ERR);
                        return true;
                    }
                };
                let sent = match sock.send_slice(&chunk) {
                    Ok(s) => s,
                    Err(_) => 0,
                };
                net_poll(n);
                sent
            };
            if done + (k as u64) >= w.total {
                crate::proc::net_wake(w.slot, w.tid, done + k as u64);
                return true;
            }
            if k == 0 {
                let mut g = NET.lock();
                if let Some(n) = g.as_mut() {
                    n.waiters.push(w);
                }
                return true;
            }
            let total = done + k as u64;
            crate::proc::net_io_set(w.slot, w.tid, ptr + k as u64, cap - k as u64, total);
            let mut g = NET.lock();
            if let Some(n) = g.as_mut() {
                n.waiters.push(w);
            }
            true
        }
        3 => {
            let (ptr, cap) = match crate::proc::net_io(w.slot, w.tid) {
                Some((p, c, _)) => (p, c),
                None => return true,
            };
            let (data, ep, eof) = {
                let mut g = NET.lock();
                let n = match g.as_mut() {
                    Some(n) => n,
                    None => return false,
                };
                let e = match get_entry(n, w.sock) {
                    Some(e) if e.kind != 0 => e,
                    _ => return false,
                };
                match e.kind {
                    1 => {
                        let sock = n.sockets.get_mut::<tcp::Socket>(e.h);
                        if !sock.may_recv() {
                            (Vec::new(), None, true)
                        } else if sock.can_recv() {
                            let mut tmp = alloc::vec![0u8; cap.min(RX_CHUNK) as usize];
                            let k = sock.recv_slice(&mut tmp).unwrap_or(0);
                            if k > 0 {
                                (tmp[..k].to_vec(), None, false)
                            } else {
                                (Vec::new(), None, false)
                            }
                        } else {
                            (Vec::new(), None, false)
                        }
                    }
                    2 => {
                        let sock = n.sockets.get_mut::<udp::Socket>(e.h);
                        let mut tmp = alloc::vec![0u8; cap.min(RX_CHUNK) as usize];
                        match sock.recv_slice(&mut tmp) {
                            Ok((k, meta)) if k > 0 => {
                                let ep = match meta.endpoint.addr {
                                    IpAddress::Ipv4(v) => {
                                        Some((u32::from_be_bytes(v.octets()), meta.endpoint.port))
                                    }
                                    _ => Some((0, 0)),
                                };
                                (tmp[..k].to_vec(), ep, false)
                            }
                            _ => (Vec::new(), None, false),
                        }
                    }
                    _ => {
                        let sock = n.sockets.get_mut::<icmp::Socket>(e.h);
                        if !sock.can_recv() {
                            (Vec::new(), None, false)
                        } else {
                            match sock.recv() {
                                Ok((buf, src)) => match icmp_take(buf, e) {
                                    Some((seq, data)) => {
                                        let take = data.len().min(cap as usize);
                                        (
                                            data[..take].to_vec(),
                                            Some((ip_be(src), seq)),
                                            false,
                                        )
                                    }
                                    None => (Vec::new(), None, false),
                                },
                                Err(_) => (Vec::new(), None, false),
                            }
                        }
                    }
                }
            };
            if !eof && data.is_empty() {
                let mut g = NET.lock();
                if let Some(n) = g.as_mut() {
                    n.waiters.push(w);
                }
                return true;
            }
            let result = if eof {
                0
            } else if crate::proc::uwrite_fill_in(w.slot, ptr, &data).is_none() {
                NET_ERR
            } else {
                if let Some((a, p)) = ep {
                    if w.ip_out != 0 {
                        let _ = crate::proc::uwrite_fill_in(w.slot, w.ip_out, &a.to_be_bytes());
                    }
                    if w.port_out != 0 {
                        let _ = crate::proc::uwrite_fill_in(w.slot, w.port_out, &p.to_be_bytes());
                    }
                }
                data.len() as u64
            };
            crate::proc::net_wake(w.slot, w.tid, result);
            true
        }
        _ => false,
    }
}

// complete every actionable waiter; the scheduler idle path calls this
// after each poll round, socket syscalls after their own poll
pub fn pump() {
    for _ in 0..64 {
        if !complete_one() {
            break;
        }
    }
}

// one completion attempt per call: the idle hook runs this from the tick
// wake path, where a bounded pass keeps the net mutex hold short - the
// 64-iteration pump is for syscall contexts that own their latency
pub fn pump_one() {
    complete_one();
}
