#![no_std]
#![no_main]

use simplex_api::{close, dup, exit, fdinfo, puts, putnum, write};

fn kind_name(k: u64, rights: u64, out: &mut [u8]) -> usize {
    let s: &[u8] = match k {
        simplex_api::FD_CLOSED => b"closed",
        simplex_api::FD_KEYBOARD => b"keyboard",
        simplex_api::FD_CONSOLE => b"console",
        simplex_api::FD_PIPE => {
            let r = if rights & 1 != 0 { b'r' } else { b'.' };
            let w = if rights & 2 != 0 { b'w' } else { b'.' };
            out[0] = b'p';
            out[1] = b'i';
            out[2] = b'p';
            out[3] = b'e';
            out[4] = b' ';
            out[5] = r;
            out[6] = w;
            return 7;
        }
        _ => b"unknown",
    };
    out[..s.len()].copy_from_slice(s);
    s.len()
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    for fd in 0..=2u64 {
        let x = fdinfo(fd);
        let mut kb = [0u8; 8];
        let n = kind_name(x & 0xFF, (x >> 8) & 0xFF, &mut kb);
        puts("fd");
        putnum(fd);
        puts(" ");
        write(1, &kb[..n]);
        puts("\n");
    }
    let d = dup(1);
    if d != u64::MAX {
        puts("dup: fd");
        putnum(d);
        puts(" console\n");
        let res = close(d);
        let x = fdinfo(d);
        if res == 0 && x & 0xFF == simplex_api::FD_CLOSED {
            puts("fd");
            putnum(d);
            puts(" closed\n");
        } else {
            puts("close broken\n");
        }
    }
    exit(0)
}
