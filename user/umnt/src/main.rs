#![no_std]
#![no_main]

use vulgaris::{
    close, exit, mkdir, mount, open, puts, read_fd, umount, write_res, MODE_RDONLY, MODE_WRONLY,
    O_CREAT,
};

fn fail(stage: &str) -> ! {
    puts("umnt: fail ");
    puts(stage);
    puts("\n");
    exit(1)
}

fn slurp(path: &[u8], buf: &mut [u8]) -> usize {
    let fd = open(path, MODE_RDONLY);
    if fd == u64::MAX {
        return usize::MAX;
    }
    let n = read_fd(fd, buf);
    let _ = close(fd);
    if n == u64::MAX {
        return usize::MAX;
    }
    n as usize
}

fn eq(hay: &[u8], needle: &[u8]) -> bool {
    hay.len() == needle.len() && &hay[..] == needle
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    if mkdir(b"/md") != 0 {
        puts("umnt: mkdir skip\n");
    }
    let fd = open(b"/md/under.txt", MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        fail("under open");
    }
    if write_res(fd, b"underlying") != 10 {
        fail("under write");
    }
    let _ = close(fd);
    if mount(1, b"/md") != 0 {
        fail("mount");
    }
    puts("umnt: mounted\n");
    let fd = open(b"/md/over.txt", MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        fail("over open");
    }
    if write_res(fd, b"on dev1") != 7 {
        fail("over write");
    }
    let _ = close(fd);
    let mut buf = [0u8; 64];
    let n = slurp(b"/md/over.txt", &mut buf);
    if n == usize::MAX || !eq(&buf[..n], b"on dev1") {
        fail("over read");
    }
    puts("umnt: over ok\n");
    let fd = open(b"/md/under.txt", MODE_RDONLY);
    if fd != u64::MAX {
        puts("umnt: fail shadow visible\n");
        exit(1)
    }
    let _ = close(fd);
    puts("umnt: shadowed ok\n");
    let busy_fd = open(b"/md/over.txt", MODE_RDONLY);
    if busy_fd == u64::MAX {
        fail("busy open");
    }
    if umount(b"/md") != u64::MAX {
        puts("umnt: fail busy not detected\n");
        exit(1)
    }
    puts("umnt: busy ok\n");
    let _ = close(busy_fd);
    if umount(b"/md") != 0 {
        fail("umount");
    }
    puts("umnt: umounted\n");
    let n = slurp(b"/md/under.txt", &mut buf);
    if n == usize::MAX || !eq(&buf[..n], b"underlying") {
        fail("under read");
    }
    puts("umnt: under ok\n");
    puts("umnt: ok\n");
    exit(0)
}
