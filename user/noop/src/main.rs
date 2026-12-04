#![no_std]
#![no_main]

use simplex_api::exit;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    exit(0)
}
