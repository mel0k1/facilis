#![no_std]
#![no_main]

use simplex_api::{close, exit, link, open, puts, readfile, unlink, write_res, MODE_WRONLY, O_CREAT};

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    let fd = open(b"tmp/orig", MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        puts("lnk: no tmp\n");
        exit(1)
    }
    write_res(fd, b"LINKDATA");
    let _ = close(fd);
    if link(b"tmp/orig", b"tmp/alias") != 0 {
        puts("lnk: link fail\n");
        exit(1)
    }
    let mut b = [0u8; 32];
    let n = readfile(b"tmp/alias", &mut b);
    let via_alias = n == 8 && &b[..8] == b"LINKDATA";
    let fd = open(b"tmp/alias", MODE_WRONLY);
    if fd == u64::MAX {
        puts("lnk: alias open fail\n");
        exit(1)
    }
    write_res(fd, b"X");
    let _ = close(fd);
    let mut b = [0u8; 32];
    let n = readfile(b"tmp/orig", &mut b);
    let shared = n == 8 && &b[..8] == b"XINKDATA";
    let u1 = unlink(b"tmp/orig");
    let n2 = readfile(b"tmp/orig", &mut b);
    let mut b = [0u8; 32];
    let n3 = readfile(b"tmp/alias", &mut b);
    let alive = u1 == 0 && n2 == u64::MAX && n3 == 8 && &b[..8] == b"XINKDATA";
    let u2 = unlink(b"tmp/alias");
    let n4 = readfile(b"tmp/alias", &mut b);
    if via_alias && shared && alive && u2 == 0 && n4 == u64::MAX {
        puts("lnk: hard links ok\n");
        exit(0)
    }
    puts("lnk: fail\n");
    exit(1)
}
