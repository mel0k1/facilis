use core::fmt::{self, Write};
use spin::Mutex;
use uart_16550::SerialPort;

static PORT: Mutex<Option<SerialPort>> = Mutex::new(None);

pub fn init() {
    let mut p = unsafe { SerialPort::new(0x3F8) };
    p.init();
    for b in b"[Z1 serial alive\n]" {
        p.send(*b);
    }
    *PORT.lock() = Some(p);
    write_bytes(&[b'Z', b'2']);
}

pub fn log_line(args: fmt::Arguments) {
    // Printing waits on the UART THR register, which is slow enough for a
    // timer tick to preempt the holder of PORT and freeze the lock forever.
    // Keep interrupts off for the whole print so the lock is never held
    // across a context switch.
    let were = x86_64::instructions::interrupts::are_enabled();
    x86_64::instructions::interrupts::disable();
    let mut guard = PORT.lock();
    if let Some(p) = guard.as_mut() {
        let _ = write!(p, "[simplex] {}\n", args);
    }
    drop(guard);
    if were {
        x86_64::instructions::interrupts::enable();
    }
    crate::frame::fbcon::log_fmt(args);
}

pub fn write_bytes(b: &[u8]) {
    let were = x86_64::instructions::interrupts::are_enabled();
    x86_64::instructions::interrupts::disable();
    let mut guard = PORT.lock();
    if let Some(p) = guard.as_mut() {
        for byte in b {
            p.send(*byte);
        }
    }
    drop(guard);
    if were {
        x86_64::instructions::interrupts::enable();
    }
    crate::frame::fbcon::write_bytes(b);
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        $crate::frame::serial::log_line(format_args!($($arg)*))
    };
}
