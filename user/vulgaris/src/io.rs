use core::fmt;
use core::fmt::Write as _;

use crate::sys;

pub struct Stdout;

impl fmt::Write for Stdout {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        sys::write(1, s.as_bytes());
        fmt::Result::Ok(())
    }
}

pub fn vprint(args: fmt::Arguments) {
    let mut out = Stdout;
    let _ = out.write_fmt(args);
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => {
        $crate::io::vprint(format_args!($($arg)*))
    };
}

#[macro_export]
macro_rules! println {
    () => {
        $crate::print!("\n")
    };
    ($($arg:tt)* ) => {
        $crate::io::vprint(format_args!("{}\n", format_args!($($arg)*)))
    };
}
