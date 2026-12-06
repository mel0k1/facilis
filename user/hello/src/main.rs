#![no_std]
#![no_main]

use vulgaris::{exit, getpid, println, puts};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    puts("hello: facilis userland alive\n");
    println!("hello: pid {}", getpid());
    exit(0)
}
