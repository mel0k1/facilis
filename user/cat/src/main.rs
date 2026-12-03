#![no_std]
#![no_main]

use simplex_api::{exit, puts, readfile, write};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut buf = [0u8; 1024];
    let n = readfile(b"etc/motd", &mut buf);
    if n == u64::MAX {
        puts("cat: no such file\n");
        exit(1)
    }
    write(1, &buf[..n as usize]);
    exit(0)
}
