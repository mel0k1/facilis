#![no_std]
#![no_main]

use vulgaris::{close, exit, list, mkdir, mount, open, puts, putnum, read_fd, write_res};

const RD: u64 = 0;
const WR: u64 = 1;
const CR: u64 = 0x40;

fn fail(stage: &str) -> ! {
    puts("mount: fail ");
    puts(stage);
    puts("\n");
    exit(1)
}

fn read_all(path: &[u8], buf: &mut [u8]) -> usize {
    let fd = open(path, RD);
    if fd == u64::MAX {
        fail("open");
    }
    let n = read_fd(fd, buf);
    let _ = close(fd);
    if n == u64::MAX {
        fail("read");
    }
    n as usize
}

fn write_read(path: &[u8], data: &[u8]) {
    let fd = open(path, WR | CR);
    if fd == u64::MAX {
        fail("creat");
    }
    if write_res(fd, data) != data.len() as u64 {
        fail("write");
    }
    let _ = close(fd);
    let mut buf = [0u8; 64];
    let n = read_all(path, &mut buf);
    if &buf[..n] != data {
        fail("match");
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut buf = [0u8; 64];
    let n = read_all(b"/data/notes", &mut buf);
    if &buf[..n] != b"mount notes v1" {
        fail("seed-data");
    }
    puts("mount: seed data ok\n");
    let mut buf2 = [0u8; 64];
    let n = read_all(b"/extra/notes", &mut buf2);
    if &buf2[..n] != b"extra notes v2" {
        fail("seed-extra");
    }
    puts("mount: seed extra ok\n");
    write_read(b"/data/mk1", b"write on dev1");
    puts("mount: rw data ok\n");
    write_read(b"/extra/mk2", b"write on dev2");
    puts("mount: rw extra ok\n");
    if mkdir(b"/mnt") != 0 {
        fail("mkdir");
    }
    if mount(2, b"/mnt") != 0 {
        fail("mount");
    }
    let mut buf3 = [0u8; 64];
    let n = read_all(b"/mnt/notes", &mut buf3);
    if &buf3[..n] != b"extra notes v2" {
        fail("seed-mnt");
    }
    puts("mount: user mount ok\n");
    let mut lb = [0u8; 512];
    let cnt = list(b"/data", &mut lb);
    if cnt == u64::MAX {
        fail("list");
    }
    puts("mount: ls ");
    putnum(cnt);
    puts("\n");
    puts("mount: ok\n");
    exit(0)
}
