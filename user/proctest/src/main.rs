#![no_std]
#![no_main]

use vulgaris::{close, exit, open, puts, read_fd, write_res};

const RD: u64 = 0;
const WR: u64 = 1;

fn fail(stage: &str) -> ! {
    puts("proctest: fail ");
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

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    if needle.len() > hay.len() {
        return false;
    }
    for i in 0..=(hay.len() - needle.len()) {
        if &hay[i..i + needle.len()] == needle {
            return true;
        }
    }
    false
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut buf = [0u8; 256];
    let n = read_all(b"/proc/uptime", &mut buf);
    if n == 0 || !buf[0].is_ascii_digit() {
        fail("uptime");
    }
    puts("proctest: uptime ok\n");
    let n = read_all(b"/proc/meminfo", &mut buf);
    if !contains(&buf[..n], b"frames") {
        fail("meminfo");
    }
    puts("proctest: meminfo ok\n");
    let n = read_all(b"/proc/version", &mut buf);
    if !contains(&buf[..n], b"facilis") {
        fail("version");
    }
    puts("proctest: version ok\n");
    let n = read_all(b"/proc/tasks", &mut buf);
    if !contains(&buf[..n], b"pid") {
        fail("tasks");
    }
    puts("proctest: tasks ok\n");
    let n = read_all(b"/proc/dentry", &mut buf);
    if !contains(&buf[..n], b"dentry") {
        fail("dentry");
    }
    puts("proctest: dentry ok\n");
    let n = read_all(b"/proc/net", &mut buf);
    if !contains(&buf[..n], b"net") {
        fail("net");
    }
    puts("proctest: net ok\n");
    let fd = open(b"/dev/null", WR);
    if fd == u64::MAX {
        fail("null open");
    }
    if write_res(fd, b"drop me") != 7 {
        fail("null write");
    }
    let _ = close(fd);
    let fd = open(b"/dev/null", RD);
    let n = read_fd(fd, &mut buf);
    if n != 0 {
        fail("null read");
    }
    let _ = close(fd);
    puts("proctest: null ok\n");
    let fd = open(b"/dev/zero", RD);
    let n = read_fd(fd, &mut buf);
    if n == 0 {
        fail("zero read");
    }
    for i in 0..n as usize {
        if buf[i] != 0 {
            fail("zero val");
        }
    }
    let _ = close(fd);
    puts("proctest: zero ok\n");
    puts("proctest: ok\n");
    exit(0)
}
