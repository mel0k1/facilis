#![no_std]
#![no_main]

use simplex_api::{clock, exit, sleep, write};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut buf = [0u8; 32];
    for i in 0..2 {
        if i > 0 {
            sleep(1000);
        }
        let n = clock(&mut buf) as usize;
        let n = n.min(buf.len());
        write(1, &buf[..n]);
    }
    exit(0)
}
