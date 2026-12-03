use x86_64::instructions::port::{Port, PortReadOnly, PortWriteOnly};

static mut DATA: Port<u16> = Port::new(0x1F0);
static mut ERR: PortReadOnly<u8> = PortReadOnly::new(0x1F1);
static mut COUNT: PortWriteOnly<u8> = PortWriteOnly::new(0x1F2);
static mut LBA_LOW: PortWriteOnly<u8> = PortWriteOnly::new(0x1F3);
static mut LBA_MID: PortWriteOnly<u8> = PortWriteOnly::new(0x1F4);
static mut LBA_HIGH: PortWriteOnly<u8> = PortWriteOnly::new(0x1F5);
static mut DRIVE: PortWriteOnly<u8> = PortWriteOnly::new(0x1F6);
static mut CMD: PortWriteOnly<u8> = PortWriteOnly::new(0x1F7);
static mut STATUS: PortReadOnly<u8> = PortReadOnly::new(0x1F7);

const BSY: u8 = 0x80;
const DRQ: u8 = 0x08;
const ERR_B: u8 = 0x01;
const CMD_READ: u8 = 0x20;
const CMD_IDENTIFY: u8 = 0xEC;
const TIMEOUT: u32 = 20_000_000;

fn wait_ready() -> bool {
    for _ in 0..TIMEOUT {
        let s = unsafe { STATUS.read() };
        if s & BSY == 0 {
            return true;
        }
    }
    false
}

fn wait_drq() -> bool {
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

pub fn init() -> bool {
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
    if !wait_drq() {
        return false;
    }
    let mut buf = [0u16; 256];
    for w in buf.iter_mut() {
        *w = unsafe { DATA.read() };
    }
    buf[0] != 0 && buf[0] != 0xFFFF
}

pub fn read_sectors(lba: u64, count: u32, out: &mut [u8]) -> bool {
    if count == 0 || count > 255 || out.len() < count as usize * 512 || lba > 0x0FFF_FFFF {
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
        CMD.write(CMD_READ);
    }
    for sector in 0..count {
        if !wait_drq() {
            return false;
        }
        let off = sector as usize * 512;
        for w in 0..256 {
            let v = unsafe { DATA.read() };
            out[off + w * 2] = v as u8;
            out[off + w * 2 + 1] = (v >> 8) as u8;
        }
        for _ in 0..50 {
            unsafe { STATUS.read() };
        }
    }
    true
}
