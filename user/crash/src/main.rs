#![no_std]
#![no_main]

use simplex_api::exit;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut x = 0x1000u64;
    for i in 0..8 {
        x += i;
    }
    let p = x as *const u64;
    let v = unsafe { core::ptr::read_volatile(p) };
    unsafe { core::ptr::write_volatile(&mut x as *mut u64, v) };
    exit(0)
}
