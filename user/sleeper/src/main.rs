#![no_std]
#![no_main]

use vulgaris::{exit, sleep};

// dynspawn target: stays alive briefly so many can overlap
#[no_mangle]
pub extern "C" fn _start() -> ! {
    sleep(700);
    exit(0)
}
