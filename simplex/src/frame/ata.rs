use core::sync::atomic::{AtomicBool, Ordering};
use x86_64::instructions::hlt;
use x86_64::instructions::port::{Port, PortReadOnly, PortWriteOnly};

use crate::frame::legacy;

const BSY: u8 = 0x80;
const DRQ: u8 = 0x08;
const ERR_B: u8 = 0x01;
const CMD_READ: u8 = 0x20;
const CMD_WRITE: u8 = 0x30;
const CMD_IDENTIFY: u8 = 0xEC;
const TIMEOUT: u32 = 20_000_000;
const IRQ_TIMEOUT_MS: u64 = 1000;

pub const MAX_DEVICES: usize = 3;

const DEV_BASE: [u16; MAX_DEVICES] = [0x1F0, 0x1F0, 0x170];
const DEV_CTRL: [u16; MAX_DEVICES] = [0x3F6, 0x3F6, 0x376];
const DEV_SLAVE: [u8; MAX_DEVICES] = [0x00, 0x10, 0x00];

pub fn channel(dev: usize) -> usize {
    if dev < 2 {
        0
    } else {
        1
    }
}

static IRQ_FLAG: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
static CH_BUSY: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];

/// Lock the ATA channel for `dev`. The no_preempt flag is saved on the
/// CALLING TASK (slot), not in shared state: a task switch between lock and
/// unlock must not leak the flag onto another task or leave the holder
/// permanently non-preemptible (observed as a chan_lock spin wedge).
/// Returns the guard for chan_unlock; None when ATA runs outside a task
/// (early boot).
fn chan_lock(dev: usize) -> Option<(usize, bool)> {
    let c = channel(dev);
    let slot = crate::proc::current_slot()?;
    let was = crate::proc::no_preempt_slot(slot);
    crate::proc::set_no_preempt(true);
    while CH_BUSY[c].swap(true, Ordering::Acquire) {
        core::hint::spin_loop();
    }
    Some((slot, was))
}

fn chan_unlock(dev: usize, guard: Option<(usize, bool)>) {
    let c = channel(dev);
    CH_BUSY[c].store(false, Ordering::Release);
    if let Some((slot, was)) = guard {
        crate::proc::set_no_preempt_slot(slot, was);
    }
}

pub fn irq_ack(dev: usize) {
    let c = channel(dev);
    unsafe { PortReadOnly::<u8>::new(DEV_BASE[dev] + 7).read() };
    IRQ_FLAG[c].store(true, Ordering::Relaxed);
    if c == 0 {
        legacy::eoi_ata();
    } else {
        legacy::eoi_ata2();
    }
}

fn irq_seen(dev: usize) -> bool {
    IRQ_FLAG[channel(dev)].swap(false, Ordering::Relaxed)
}

fn settle(dev: usize) {
    for _ in 0..50 {
        unsafe { PortReadOnly::<u8>::new(DEV_BASE[dev] + 7).read() };
    }
}

fn wait_ready(dev: usize) -> bool {
    for _ in 0..TIMEOUT {
        let s = unsafe { PortReadOnly::<u8>::new(DEV_BASE[dev] + 7).read() };
        if s & BSY == 0 {
            return true;
        }
    }
    false
}

fn wait_drq_poll(dev: usize) -> bool {
    for _ in 0..TIMEOUT {
        let s = unsafe { PortReadOnly::<u8>::new(DEV_BASE[dev] + 7).read() };
        if s & BSY == 0 && s & DRQ != 0 {
            return true;
        }
        if s & (BSY | ERR_B) == ERR_B {
            return false;
        }
    }
    false
}

fn wait_drq_irq(dev: usize) -> bool {
    let deadline = legacy::uptime_ms() + IRQ_TIMEOUT_MS;
    loop {
        let s = unsafe { PortReadOnly::<u8>::new(DEV_BASE[dev] + 7).read() };
        if s & BSY == 0 && s & DRQ != 0 {
            return true;
        }
        if s & (BSY | ERR_B) == ERR_B {
            return false;
        }
        if legacy::uptime_ms() >= deadline {
            return wait_drq_poll(dev);
        }
        if x86_64::instructions::interrupts::are_enabled() {
            hlt();
        }
    }
}

fn wait_bsy_irq(dev: usize) -> bool {
    let deadline = legacy::uptime_ms() + IRQ_TIMEOUT_MS;
    loop {
        let s = unsafe { PortReadOnly::<u8>::new(DEV_BASE[dev] + 7).read() };
        if s & BSY == 0 {
            return true;
        }
        if s & ERR_B != 0 {
            return false;
        }
        if legacy::uptime_ms() >= deadline {
            for _ in 0..TIMEOUT {
                let s = unsafe { PortReadOnly::<u8>::new(DEV_BASE[dev] + 7).read() };
                if s & BSY == 0 {
                    return true;
                }
            }
            return false;
        }
        if x86_64::instructions::interrupts::are_enabled() {
            hlt();
        }
    }
}

pub fn init(dev: usize) -> bool {
    unsafe { PortWriteOnly::<u8>::new(DEV_CTRL[dev]).write(0) };
    if !wait_ready(dev) {
        return false;
    }
    unsafe {
        PortWriteOnly::<u8>::new(DEV_BASE[dev] + 2).write(0);
        PortWriteOnly::<u8>::new(DEV_BASE[dev] + 3).write(0);
        PortWriteOnly::<u8>::new(DEV_BASE[dev] + 4).write(0);
        PortWriteOnly::<u8>::new(DEV_BASE[dev] + 5).write(0);
        PortWriteOnly::<u8>::new(DEV_BASE[dev] + 6).write(0xA0 | DEV_SLAVE[dev]);
    }
    for _ in 0..2000 {
        unsafe { PortReadOnly::<u8>::new(DEV_BASE[dev] + 7).read() };
    }
    unsafe { PortWriteOnly::<u8>::new(DEV_BASE[dev] + 7).write(CMD_IDENTIFY) };
    let s = unsafe { PortReadOnly::<u8>::new(DEV_BASE[dev] + 7).read() };
    if s == 0 {
        return false;
    }
    if !wait_drq_poll(dev) {
        return false;
    }
    let mut buf = [0u16; 256];
    for w in buf.iter_mut() {
        *w = unsafe { Port::<u16>::new(DEV_BASE[dev]).read() };
    }
    buf[0] != 0 && buf[0] != 0xFFFF
}

fn setup(dev: usize, lba: u64, count: u32) -> bool {
    if count == 0 || count > 255 || lba > 0x0FFF_FFFF {
        return false;
    }
    if !wait_ready(dev) {
        return false;
    }
    unsafe {
        PortWriteOnly::<u8>::new(DEV_BASE[dev] + 6)
            .write(0xE0 | DEV_SLAVE[dev] | ((lba >> 24) & 0x0F) as u8);
    }
    for _ in 0..2000 {
        unsafe { PortReadOnly::<u8>::new(DEV_BASE[dev] + 7).read() };
    }
    unsafe {
        PortWriteOnly::<u8>::new(DEV_BASE[dev] + 2).write(count as u8);
        PortWriteOnly::<u8>::new(DEV_BASE[dev] + 3).write(lba as u8);
        PortWriteOnly::<u8>::new(DEV_BASE[dev] + 4).write((lba >> 8) as u8);
        PortWriteOnly::<u8>::new(DEV_BASE[dev] + 5).write((lba >> 16) as u8);
    }
    true
}

pub fn read_sectors(dev: usize, lba: u64, count: u32, out: &mut [u8]) -> bool {
    if dev >= MAX_DEVICES || out.len() < count as usize * 512 {
        return false;
    }
    let guard = chan_lock(dev);
    let ok = read_sectors_locked(dev, lba, count, out);
    chan_unlock(dev, guard);
    ok
}

fn read_sectors_locked(dev: usize, lba: u64, count: u32, out: &mut [u8]) -> bool {
    if !setup(dev, lba, count) {
        return false;
    }
    irq_seen(dev);
    unsafe { PortWriteOnly::<u8>::new(DEV_BASE[dev] + 7).write(CMD_READ) };
    for sector in 0..count {
        if !wait_drq_irq(dev) {
            return false;
        }
        let off = sector as usize * 512;
        for w in 0..256 {
            let v = unsafe { Port::<u16>::new(DEV_BASE[dev]).read() };
            out[off + w * 2] = v as u8;
            out[off + w * 2 + 1] = (v >> 8) as u8;
        }
        settle(dev);
    }
    true
}

pub fn write_sectors(dev: usize, lba: u64, count: u32, data: &[u8]) -> bool {
    if dev >= MAX_DEVICES || data.len() < count as usize * 512 {
        return false;
    }
    let guard = chan_lock(dev);
    let ok = write_sectors_locked(dev, lba, count, data);
    chan_unlock(dev, guard);
    ok
}

fn write_sectors_locked(dev: usize, lba: u64, count: u32, data: &[u8]) -> bool {
    if !setup(dev, lba, count) {
        return false;
    }
    irq_seen(dev);
    unsafe { PortWriteOnly::<u8>::new(DEV_BASE[dev] + 7).write(CMD_WRITE) };
    for sector in 0..count {
        if !wait_drq_irq(dev) {
            return false;
        }
        let off = sector as usize * 512;
        for w in 0..256 {
            let v = data[off + w * 2] as u16 | ((data[off + w * 2 + 1] as u16) << 8);
            unsafe { Port::<u16>::new(DEV_BASE[dev]).write(v) };
        }
        settle(dev);
        if !wait_bsy_irq(dev) {
            return false;
        }
    }
    true
}
