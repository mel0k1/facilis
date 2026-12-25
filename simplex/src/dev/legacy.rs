use core::sync::atomic::{AtomicU64, Ordering};

use crate::frame::io::outb;

pub static TICKS: AtomicU64 = AtomicU64::new(0);

pub fn init() {
    outb(0x20, 0x11);
    outb(0xA0, 0x11);
    outb(0x21, 0x20);
    outb(0xA1, 0x28);
    outb(0x21, 0x04);
    outb(0xA1, 0x02);
    outb(0x21, 0x01);
    outb(0xA1, 0x01);
    outb(0x21, 0b1111_1000);
    outb(0xA1, 0b1011_1111);
    outb(0x43, 0b0011_0100);
    let div: u16 = 11932;
    outb(0x40, (div & 0xFF) as u8);
    outb(0x40, (div >> 8) as u8);
}

pub fn eoi_timer() {
    outb(0x20, 0x20);
}

pub fn eoi_keyboard() {
    outb(0x20, 0x20);
}

pub fn eoi_ata() {
    outb(0xA0, 0x20);
    outb(0x20, 0x20);
}

pub fn eoi_ata2() {
    outb(0xA0, 0x20);
    outb(0x20, 0x20);
}

// pic mask register is readable, so one line can go live at runtime -
// the pci card announces its line in config space
pub fn unmask_irq(line: u8) {
    if line < 8 {
        let m = crate::frame::io::inb(0x21) & !(1 << line);
        outb(0x21, m);
    } else if line < 16 {
        let m = crate::frame::io::inb(0xA1) & !(1 << (line - 8));
        outb(0xA1, m);
    }
}

// slave lines also need the master eoi through the cascade
pub fn eoi_irq(line: u8) {
    if line < 8 {
        outb(0x20, 0x20);
    } else if line < 16 {
        outb(0xA0, 0x20);
        outb(0x20, 0x20);
    }
}

pub fn uptime_ms() -> u64 {
    TICKS.load(Ordering::Relaxed) * 10
}
