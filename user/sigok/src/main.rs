#![no_std]
#![no_main]

use vulgaris::{exit, puts};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    puts("sigint: shell alive\n");
    exit(0)
}
