#![no_std]
#![no_main]

use simplex_api::{exit, puts, spawn, wait};

fn num_str(mut n: u64, out: &mut [u8; 20]) -> usize {
    if n == 0 {
        out[19] = b'0';
        return 1;
    }
    let mut i = 20;
    while n > 0 {
        i -= 1;
        out[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    20 - i
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    puts("facilis init: starting fetch\n");
    let pid = spawn(b"fetch");
    let code = wait(pid);
    let mut digits = [0u8; 20];
    let nd = num_str(code, &mut digits);
    puts("facilis init: fetch exited with ");
    let slice: &[u8] = &digits[20 - nd..];
    simplex_api::write(1, slice);
    puts("\n");
    exit(0)
}
