#![no_std]
#![no_main]

use simplex_api::{exit, write};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    for n in 1..=5 {
        let mut b = [0u8; 3];
        b[0] = b'0' + n;
        b[1] = b'\n';
        write(1, &b[..2]);
    }
    exit(0)
}
