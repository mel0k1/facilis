#![no_std]
#![no_main]

use simplex_api::{exit, puts};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    puts("sigint: shell alive\n");
    exit(0)
}
