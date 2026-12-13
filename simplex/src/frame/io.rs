use uart_16550::SerialPort;
use x86_64::instructions::port::Port;

pub fn inb(p: u16) -> u8 {
    unsafe { Port::<u8>::new(p).read() }
}

pub fn outb(p: u16, v: u8) {
    unsafe { Port::<u8>::new(p).write(v) }
}

pub fn inw(p: u16) -> u16 {
    unsafe { Port::<u16>::new(p).read() }
}

pub fn outw(p: u16, v: u16) {
    unsafe { Port::<u16>::new(p).write(v) }
}

pub fn inl(p: u16) -> u32 {
    unsafe { Port::<u32>::new(p).read() }
}

pub fn outl(p: u16, v: u32) {
    unsafe { Port::<u32>::new(p).write(v) }
}

pub fn uart_init() -> SerialPort {
    let mut p = unsafe { SerialPort::new(0x3F8) };
    p.init();
    p
}
