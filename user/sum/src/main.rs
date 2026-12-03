#![no_std]
#![no_main]

use simplex_api::{exit, puts, putnum, read};

fn parse_line(buf: &[u8], total: &mut u64, acc: &mut u32) {
    for &c in buf {
        if c.is_ascii_digit() {
            *acc = *acc * 10 + (c - b'0') as u32;
        } else {
            *total += *acc as u64;
            *acc = 0;
        }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut buf = [0u8; 64];
    let mut total = 0u64;
    let mut acc = 0u32;
    loop {
        let n = read(&mut buf) as usize;
        if n == 0 || n > buf.len() {
            break;
        }
        parse_line(&buf[..n], &mut total, &mut acc);
    }
    puts("sum: ");
    putnum(total);
    puts("\n");
    exit(0)
}
