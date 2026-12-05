#![no_std]
#![no_main]

use simplex_api::{putnum, puts, sleep};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut n = 0u64;
    loop {
        puts("spin: tick ");
        putnum(n);
        puts("\n");
        sleep(100);
        n += 1;
    }
}
