#![no_std]
#![no_main]

use simplex_api::{
    close, errno, exit, is_err, open, putnum, puts, raw6, readv, writev, EACCES, EBADF, EFAULT,
    EINVAL, MODE_RDONLY, MODE_WRONLY, O_CREAT, SYS_WRITEV,
};

const WILD: u64 = 0xdead_0000_0000;

fn fail(tag: &str) -> ! {
    puts("iov: ");
    puts(tag);
    puts(" fail\n");
    exit(1)
}

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    let fd = open(b"tmp/iovd", MODE_WRONLY | O_CREAT);
    if is_err(fd) {
        fail("open w")
    }
    let w = writev(fd, &[b"hello ", b"iov ", b"world!"]);
    if w != 16 {
        puts("iov: writev ret ");
        putnum(w);
        puts(" want 16\n");
        exit(1)
    }
    let _ = close(fd);

    let fd = open(b"tmp/iovd", MODE_RDONLY);
    if is_err(fd) {
        fail("open r")
    }
    let mut b1 = [0u8; 6];
    let mut b2 = [0u8; 4];
    let mut b3 = [0u8; 20];
    let n = readv(fd, &mut [&mut b1, &mut b2, &mut b3]);
    if n != 16 {
        puts("iov: readv ret ");
        putnum(n);
        puts(" want 16\n");
        exit(1)
    }
    if &b1 != b"hello " || &b2 != b"iov " || &b3[..6] != b"world!" {
        fail("data mismatch")
    }
    let _ = close(fd);
    puts("iov: writev/readv ok\n");

    let e = writev(9999, &[b"x"]);
    if !is_err(e) || errno() != EBADF {
        fail("badfd errno")
    }
    let fd = open(b"tmp/iovd", MODE_RDONLY);
    if is_err(fd) {
        fail("open r2")
    }
    let e = writev(fd, &[b"x"]);
    if !is_err(e) || errno() != EACCES {
        fail("rdonly errno")
    }
    let _ = close(fd);
    let empty: [&[u8]; 0] = [];
    let e = writev(9999, &empty);
    if !is_err(e) || errno() != EINVAL {
        fail("zero count errno")
    }
    let mut wild_iov = [WILD, 8u64];
    let e = raw6(SYS_WRITEV, 1, wild_iov.as_mut_ptr() as u64, 1, 0, 0, 0);
    if e != (-EFAULT) as u64 {
        puts("iov: efault ret ");
        putnum(e);
        puts("\n");
        exit(1)
    }
    puts("iov: err ok\n");

    let fdp = open(b"tmp/iovp", MODE_WRONLY | O_CREAT);
    if is_err(fdp) {
        fail("open p")
    }
    let p0 = *b"xy";
    let mut part_iov = [p0.as_ptr() as u64, 2u64, WILD, 8u64];
    let e = raw6(SYS_WRITEV, fdp, part_iov.as_mut_ptr() as u64, 2, 0, 0, 0);
    if e != 2 {
        puts("iov: partial ret ");
        putnum(e);
        puts(" want 2\n");
        exit(1)
    }
    let _ = close(fdp);
    let fdp = open(b"tmp/iovp", MODE_RDONLY);
    if is_err(fdp) {
        fail("open p r")
    }
    let mut rb = [0u8; 4];
    let n = readv(fdp, &mut [&mut rb]);
    if n != 2 || &rb[..2] != b"xy" {
        fail("partial readback")
    }
    let _ = close(fdp);
    puts("iov: partial ok\n");
    puts("iov: ok\n");
    exit(0)
}
