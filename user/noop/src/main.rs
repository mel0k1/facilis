#![no_std]
#![no_main]

use vulgaris::exit;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    exit(0)
}
