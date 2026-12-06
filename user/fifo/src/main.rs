#![no_std]
#![no_main]

use vulgaris::{
    close, exit, fork, mknod, open, putnum, puts, read_fd, sleep, unlink, wait, write_res,
    MODE_RDONLY, MODE_WRONLY, S_IFIFO,
};

fn fail(stage: &str, code: u64) -> ! {
    puts("fifo: fail ");
    puts(stage);
    puts(" ");
    putnum(code);
    puts("\n");
    exit(1)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    if mknod(b"/f1", S_IFIFO) != 0 {
        fail("mknod", 0);
    }
    puts("fifo: mknod ok\n");
    if mknod(b"/f1", S_IFIFO) != u64::MAX {
        fail("dup", 0);
    }
    puts("fifo: dup ok\n");
    let child = fork();
    if child == 0 {
        let fd = open(b"/f1", MODE_RDONLY);
        if fd == u64::MAX {
            fail("reader open", 0);
        }
        let mut buf = [0u8; 32];
        let n = read_fd(fd, &mut buf);
        let _ = close(fd);
        if n != 8 {
            fail("reader read", n);
        }
        if &buf[..8] != b"fifo msg" {
            fail("reader data", 0);
        }
        puts("fifo: child got [fifo msg]\n");
        exit(0)
    }
    sleep(150);
    let fd = open(b"/f1", MODE_WRONLY);
    if fd == u64::MAX {
        fail("writer open", 0);
    }
    if write_res(fd, b"fifo msg") != 8 {
        fail("writer write", 0);
    }
    let _ = close(fd);
    let code = wait(child);
    if code != 0 {
        fail("child code", code);
    }
    if unlink(b"/f1") != 0 {
        fail("unlink", 0);
    }
    if open(b"/f1", MODE_RDONLY) != u64::MAX {
        fail("gone", 0);
    }
    puts("fifo: gone ok\n");
    puts("fifo: ok\n");
    exit(0)
}
