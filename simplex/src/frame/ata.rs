use core::sync::atomic::{AtomicBool, Ordering};
use x86_64::instructions::hlt;
use x86_64::instructions::port::{Port, PortReadOnly, PortWriteOnly};

use crate::frame::legacy;

static mut DATA: Port<u16> = Port::new(0x1F0);
static mut ERR: PortReadOnly<u8> = PortReadOnly::new(0x1F1);
static mut COUNT: PortWriteOnly<u8> = PortWriteOnly::new(0x1F2);
static mut LBA_LOW: PortWriteOnly<u8> = PortWriteOnly::new(0x1F3);
static mut LBA_MID: PortWriteOnly<u8> = PortWriteOnly::new(0x1F4);
static mut LBA_HIGH: PortWriteOnly<u8> = PortWriteOnly::new(0x1F5);
static mut DRIVE: PortWriteOnly<u8> = PortWriteOnly::new(0x1F6);
static mut CMD: PortWriteOnly<u8> = PortWriteOnly::new(0x1F7);
static mut STATUS: PortReadOnly<u8> = PortReadOnly::new(0x1F7);
static mut CONTROL: PortWriteOnly<u8> = PortWriteOnly::new(0x3F6);

static IRQ_FLAG: AtomicBool = AtomicBool::new(false);

const BSY: u8 = 0x80;
const DRQ: u8 = 0x08;
const ERR_B: u8 = 0x01;
const CMD_READ: u8 = 0x20;
const CMD_WRITE: u8 = 0x30;
const CMD_IDENTIFY: u8 = 0xEC;
const TIMEOUT: u32 = 20_000_000;
const IRQ_TIMEOUT_MS: u64 = 1000;

pub fn irq_ack() {
    unsafe { STATUS.read() };
    IRQ_FLAG.store(true, Ordering::Relaxed);
    legacy::eoi_ata();
}

fn irq_seen() -> bool {
    IRQ_FLAG.swap(false, Ordering::Relaxed)
}

fn settle() {
    for _ in 0..50 {
        unsafe { STATUS.read() };
    }
}

fn wait_ready() -> bool {
    for _ in 0..TIMEOUT {
        let s = unsafe { STATUS.read() };
        if s & BSY == 0 {
            return true;
        }
    }
    false
}

fn wait_drq_poll() -> bool {
    for _ in 0..TIMEOUT {
        let s = unsafe { STATUS.read() };
        if s & BSY == 0 && s & DRQ != 0 {
            return true;
        }
        if s & (BSY | ERR_B) == ERR_B {
            return false;
        }
    }
    false
}

fn wait_drq_irq() -> bool {
    let deadline = legacy::uptime_ms() + IRQ_TIMEOUT_MS;
    loop {
        let s = unsafe { STATUS.read() };
        if s & BSY == 0 && s & DRQ != 0 {
            return true;
        }
        if s & (BSY | ERR_B) == ERR_B {
            return false;
        }
        if legacy::uptime_ms() >= deadline {
            return wait_drq_poll();
        }
        if x86_64::instructions::interrupts::are_enabled() {
            unsafe { hlt() };
        }
    }
}

fn wait_bsy_irq() -> bool {
    let deadline = legacy::uptime_ms() + IRQ_TIMEOUT_MS;
    loop {
        let s = unsafe { STATUS.read() };
        if s & BSY == 0 {
            return true;
        }
        if s & ERR_B != 0 {
            return false;
        }
        if legacy::uptime_ms() >= deadline {
            for _ in 0..TIMEOUT {
                let s = unsafe { STATUS.read() };
                if s & BSY == 0 {
                    return true;
                }
            }
            return false;
        }
        if x86_64::instructions::interrupts::are_enabled() {
            unsafe { hlt() };
        }
    }
}

pub fn init() -> bool {
    unsafe { CONTROL.write(0) };
    if !wait_ready() {
        return false;
    }
    unsafe {
        COUNT.write(0);
        LBA_LOW.write(0);
        LBA_MID.write(0);
        LBA_HIGH.write(0);
        DRIVE.write(0xA0);
    }
    for _ in 0..2000 {
        unsafe { STATUS.read() };
    }
    unsafe { CMD.write(CMD_IDENTIFY) };
    let s = unsafe { STATUS.read() };
    if s == 0 {
        return false;
    }
    if !wait_drq_poll() {
        return false;
    }
    let mut buf = [0u16; 256];
    for w in buf.iter_mut() {
        *w = unsafe { DATA.read() };
    }
    buf[0] != 0 && buf[0] != 0xFFFF
}

fn setup(lba: u64, count: u32) -> bool {
    if count == 0 || count > 255 || lba > 0x0FFF_FFFF {
        return false;
    }
    if !wait_ready() {
        return false;
    }
    unsafe {
        DRIVE.write(0xE0 | ((lba >> 24) & 0x0F) as u8);
        for _ in 0..2000 {
            STATUS.read();
        }
        COUNT.write(count as u8);
        LBA_LOW.write(lba as u8);
        LBA_MID.write((lba >> 8) as u8);
        LBA_HIGH.write((lba >> 16) as u8);
    }
    true
}

pub fn read_sectors(lba: u64, count: u32, out: &mut [u8]) -> bool {
    if out.len() < count as usize * 512 {
        return false;
    }
    if !setup(lba, count) {
        return false;
    }
    irq_seen();
    unsafe { CMD.write(CMD_READ) };
    for sector in 0..count {
        if !wait_drq_irq() {
            return false;
        }
        let off = sector as usize * 512;
        for w in 0..256 {
            let v = unsafe { DATA.read() };
            out[off + w * 2] = v as u8;
            out[off + w * 2 + 1] = (v >> 8) as u8;
        }
        settle();
    }
    true
}

pub fn write_sectors(lba: u64, count: u32, data: &[u8]) -> bool {
    if data.len() < count as usize * 512 {
        return false;
    }
    if !setup(lba, count) {
        return false;
    }
    irq_seen();
    unsafe { CMD.write(CMD_WRITE) };
    for sector in 0..count {
        if !wait_drq_irq() {
            return false;
        }
        let off = sector as usize * 512;
        for w in 0..256 {
            let v = data[off + w * 2] as u16 | ((data[off + w * 2 + 1] as u16) << 8);
            unsafe { DATA.write(v) };
        }
        settle();
        if !wait_bsy_irq() {
            return false;
        }
    }
    true
}
