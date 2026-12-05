#![no_std]
#![no_main]

use simplex_api::exit;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut x = 1u64;
    for i in 0..4 {
        x += i;
    }
    if x == 7 {
        unsafe { core::arch::asm!("int 0x21", options(noreturn, nostack)) };
    }
    exit(0)
}
