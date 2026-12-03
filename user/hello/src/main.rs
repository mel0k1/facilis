#![no_std]
#![no_main]

use simplex_api::{exit, getpid, puts, putnum};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    puts("hello: facilis userland alive\n");
    let pid = getpid();
    puts("hello: pid ");
    putnum(pid);
    puts("\n");
    exit(0)
}
