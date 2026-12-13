#![no_std]
#![no_main]

use vulgaris::{
    close, exit, mkdir, mount_ram, open, puts, read_fd, rename, umount, unlink, write_res,
    MODE_RDONLY, MODE_WRONLY, O_CREAT,
};

fn fail(stage: &str) -> ! {
    puts("ramfs: fail ");
    puts(stage);
    puts("\n");
    exit(1)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    if mkdir(b"/ram") != 0 {
        // exists already - fine, mounting over an empty dir still works
    }
    if mount_ram(b"/ram") != 0 {
        fail("mount");
    }
    puts("ramfs: mounted ok\n");
    let fd = open(b"/ram/f", MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        fail("creat");
    }
    if write_res(fd, b"ram payload") != 11 {
        fail("write");
    }
    let _ = close(fd);
    let fd = open(b"/ram/f", MODE_RDONLY);
    if fd == u64::MAX {
        fail("open");
    }
    let mut buf = [0u8; 32];
    let n = read_fd(fd, &mut buf);
    let _ = close(fd);
    if n != 11 || &buf[..11] != b"ram payload" {
        fail("read");
    }
    puts("ramfs: rw ok\n");
    if rename(b"/ram/f", b"/ram/g") != 0 {
        fail("rename");
    }
    let fd = open(b"/ram/g", MODE_RDONLY);
    if fd == u64::MAX {
        fail("renamed open");
    }
    let n = read_fd(fd, &mut buf);
    let _ = close(fd);
    if n != 11 {
        fail("renamed read");
    }
    puts("ramfs: rename ok\n");
    if unlink(b"/ram/g") != 0 {
        fail("unlink");
    }
    let fd = open(b"/ram/g", MODE_RDONLY);
    if fd != u64::MAX {
        fail("unlinked visible");
    }
    puts("ramfs: unlink ok\n");
    if umount(b"/ram") != 0 {
        fail("umount");
    }
    if mount_ram(b"/ram") != 0 {
        fail("remount");
    }
    let fd = open(b"/ram/g", MODE_RDONLY);
    if fd != u64::MAX {
        fail("stale file after remount");
    }
    puts("ramfs: fresh ok\n");
    let _ = umount(b"/ram");
    puts("ramfs: ok\n");
    exit(0)
}
