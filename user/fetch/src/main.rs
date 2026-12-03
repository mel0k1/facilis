#![no_std]
#![no_main]

use simplex_api::{exit, info, write};

const ART: &str = include_str!("../art.txt");

#[no_mangle]
pub extern "C" fn _start() -> ! {
    write(1, ART.as_bytes());
    let mut buf = [0u8; 256];
    let n = info(&mut buf) as usize;
    let n = n.min(buf.len());
    write(1, &buf[..n]);
    exit(0)
}
