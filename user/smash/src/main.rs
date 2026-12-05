#![no_std]
#![no_main]

use simplex_api::{exit, puts};
use core::hint::black_box;

fn deep(n: u64) -> u64 {
    let buf = [0u8; 512];
    black_box(buf[0]) as u64 + if n == 0 { 0 } else { deep(n - 1) }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    puts("smash: recursing into the stack guard\n");
    let r = deep(1_000_000);
    puts("smash: survived without hitting guard?!\n");
    exit(r & 0xFF)
}

