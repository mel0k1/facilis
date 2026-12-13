#![no_std]
#![no_main]

use vulgaris::{close, exit, pipe2, poll, puts, read_fd, write, POLLIN};

fn fail(stage: &str) -> ! {
    puts("poll: fail ");
    puts(stage);
    puts("\n");
    exit(1)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let (r, w) = pipe2();
    if r == 0 || r == u64::MAX {
        fail("pipe")
    }
    let mut fds = [r | (POLLIN << 32)];
    if poll(&mut fds, 0) != 0 {
        fail("empty")
    }
    puts("poll: empty ok\n");

    if write(w, b"x") != 1 {
        fail("write")
    }
    if poll(&mut fds, 0) != 1 || (fds[0] >> 48) & 1 != 1 {
        fail("ready")
    }
    puts("poll: ready ok\n");

    if poll(&mut fds, 100) != 1 {
        fail("block")
    }
    puts("poll: block ok\n");

    let (r2, w2) = pipe2();
    if r2 == 0 || r2 == u64::MAX {
        fail("pipe2")
    }
    let mut fds2 = [r2 | (POLLIN << 32)];
    if poll(&mut fds2, 60) != 0 {
        fail("timeout")
    }
    puts("poll: timeout ok\n");

    let _ = close(w);
    let mut buf = [0u8; 1];
    if read_fd(r, &mut buf) != 1 || buf[0] != b'x' {
        fail("read")
    }
    if poll(&mut fds, 0) != 1 {
        fail("eof")
    }
    puts("poll: eof ok\n");

    let _ = close(r);
    let _ = close(r2);
    let _ = close(w2);
    puts("poll: ok\n");
    exit(0)
}
