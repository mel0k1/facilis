use core::sync::atomic::{AtomicU64, Ordering};
use pic8259::ChainedPics;
use x86_64::instructions::port::Port;

pub static TICKS: AtomicU64 = AtomicU64::new(0);

static mut PICS: ChainedPics = unsafe { ChainedPics::new(0x20, 0x28) };

pub fn init() {
    unsafe {
        (*core::ptr::addr_of_mut!(PICS)).initialize();
    }
    let mut master_mask: Port<u8> = Port::new(0x21);
    let mut slave_mask: Port<u8> = Port::new(0xA1);
    unsafe {
        master_mask.write(0b1111_1000u8);
        slave_mask.write(0b1011_1111u8);
    }
    let mut cmd: Port<u8> = Port::new(0x43);
    let mut ch0: Port<u8> = Port::new(0x40);
    let div: u16 = 11932;
    unsafe {
        cmd.write(0b0011_0100u8);
        ch0.write((div & 0xFF) as u8);
        ch0.write((div >> 8) as u8);
    }
}

pub fn eoi_timer() {
    unsafe {
        (*core::ptr::addr_of_mut!(PICS)).notify_end_of_interrupt(0x20);
    }
}

pub fn eoi_keyboard() {
    unsafe {
        (*core::ptr::addr_of_mut!(PICS)).notify_end_of_interrupt(0x21);
    }
}

pub fn eoi_ata() {
    unsafe {
        (*core::ptr::addr_of_mut!(PICS)).notify_end_of_interrupt(0x2E);
    }
}

pub fn eoi_ata2() {
    unsafe {
        (*core::ptr::addr_of_mut!(PICS)).notify_end_of_interrupt(0x2F);
    }
}

pub fn uptime_ms() -> u64 {
    TICKS.load(Ordering::Relaxed) * 10
}
