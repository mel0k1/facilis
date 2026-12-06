use core::fmt::{self, Write};
use spin::Mutex;
use uart_16550::SerialPort;

static PORT: Mutex<Option<SerialPort>> = Mutex::new(None);

pub fn init() {
    let mut p = unsafe { SerialPort::new(0x3F8) };
    p.init();
    *PORT.lock() = Some(p);
}

pub fn log_line(args: fmt::Arguments) {
    let mut guard = PORT.lock();
    if let Some(p) = guard.as_mut() {
        let _ = write!(p, "[simplex] {}\n", args);
    }
    drop(guard);
    crate::frame::fbcon::log_fmt(args);
}

pub fn write_bytes(b: &[u8]) {
    let mut guard = PORT.lock();
    if let Some(p) = guard.as_mut() {
        for byte in b {
            p.send(*byte);
        }
    }
    drop(guard);
    crate::frame::fbcon::write_bytes(b);
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        $crate::frame::serial::log_line(format_args!($($arg)*))
    };
}
