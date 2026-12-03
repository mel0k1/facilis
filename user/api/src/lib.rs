#![no_std]

use core::arch::asm;
use core::panic::PanicInfo;

pub const SYS_WRITE: u64 = 0;
pub const SYS_EXIT: u64 = 1;
pub const SYS_SPAWN: u64 = 2;
pub const SYS_WAIT: u64 = 3;
pub const SYS_INFO: u64 = 4;
pub const SYS_READ: u64 = 5;
pub const SYS_CLOCK: u64 = 6;
pub const SYS_SLEEP: u64 = 7;
pub const SYS_GETPID: u64 = 8;
pub const SYS_YIELD: u64 = 9;
pub const SYS_SPAWNIN: u64 = 10;
pub const SYS_PIPE: u64 = 11;
pub const SYS_FDINFO: u64 = 12;
pub const SYS_DUP: u64 = 13;
pub const SYS_CLOSE: u64 = 14;
pub const SYS_LIST: u64 = 15;
pub const SYS_READFILE: u64 = 16;

pub const FD_CLOSED: u64 = 0;
pub const FD_KEYBOARD: u64 = 1;
pub const FD_CONSOLE: u64 = 2;
pub const FD_PIPE: u64 = 3;

pub const KIND_FILE: u8 = 0;
pub const KIND_DIR: u8 = 1;

pub struct Entry<'a> {
    pub kind: u8,
    buf: &'a [u8],
    start: usize,
    end: usize,
}

impl<'a> Entry<'a> {
    pub fn name_bytes(&self) -> &'a [u8] {
        &self.buf[self.start..self.end]
    }
    pub fn name(&self) -> &'a str {
        core::str::from_utf8(self.name_bytes()).unwrap_or("?")
    }
}

pub struct Iter<'a> {
    buf: &'a [u8],
    pos: usize,
    left: usize,
}

impl<'a> Iter<'a> {
    pub fn new(buf: &'a [u8], count: usize) -> Self {
        Iter { buf, pos: 0, left: count }
    }
}

impl<'a> Iterator for Iter<'a> {
    type Item = Entry<'a>;
    fn next(&mut self) -> Option<Entry<'a>> {
        if self.left == 0 || self.pos >= self.buf.len() {
            return None;
        }
        let kind = self.buf[self.pos];
        let start = self.pos + 1;
        let end = self.buf[start..].iter().position(|&b| b == 0)? + start;
        let entry = Entry { kind, buf: self.buf, start, end };
        self.pos = end + 1;
        self.left -= 1;
        Some(entry)
    }
}

fn sys3(num: u64, a1: u64, a2: u64, a3: u64) -> u64 {
    let ret;
    unsafe {
        asm!(
            "int 0x80",
            inlateout("rax") num => ret,
            in("rdi") a1,
            in("rsi") a2,
            in("rdx") a3,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack)
        );
    }
    ret
}

pub fn write(fd: u64, buf: &[u8]) {
    sys3(SYS_WRITE, fd, buf.as_ptr() as u64, buf.len() as u64);
}

pub fn puts(s: &str) {
    write(1, s.as_bytes());
}

pub fn read(buf: &mut [u8]) -> u64 {
    sys3(SYS_READ, 0, buf.as_mut_ptr() as u64, buf.len() as u64)
}

pub fn clock(buf: &mut [u8]) -> u64 {
    sys3(SYS_CLOCK, buf.as_mut_ptr() as u64, buf.len() as u64, 0)
}

pub fn sleep(ms: u64) -> u64 {
    sys3(SYS_SLEEP, ms, 0, 0)
}

pub fn getpid() -> u64 {
    sys3(SYS_GETPID, 0, 0, 0)
}

pub fn yield_now() -> u64 {
    sys3(SYS_YIELD, 0, 0, 0)
}

pub fn spawn(name: &[u8]) -> u64 {
    sys3(SYS_SPAWN, name.as_ptr() as u64, name.len() as u64, 0)
}

pub fn spawn_in(name: &[u8], handle: u64, mode: u64) -> u64 {
    sys3(
        SYS_SPAWNIN,
        name.as_ptr() as u64,
        name.len() as u64,
        handle | (mode << 32),
    )
}

pub fn pipe() -> u64 {
    sys3(SYS_PIPE, 0, 0, 0)
}

pub fn fdinfo(fd: u64) -> u64 {
    sys3(SYS_FDINFO, fd, 0, 0)
}

pub fn dup(fd: u64) -> u64 {
    sys3(SYS_DUP, fd, 0, 0)
}

pub fn close(fd: u64) -> u64 {
    sys3(SYS_CLOSE, fd, 0, 0)
}

pub fn list(path: &[u8], buf: &mut [u8]) -> u64 {
    sys3(
        SYS_LIST,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64 | ((buf.len() as u64) << 48),
    )
}

pub fn readfile(path: &[u8], buf: &mut [u8]) -> u64 {
    sys3(
        SYS_READFILE,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64 | ((buf.len() as u64) << 48),
    )
}

pub fn puts_fd(fd: u64, s: &str) {
    write(fd, s.as_bytes());
}

pub fn read_fd(fd: u64, buf: &mut [u8]) -> u64 {
    sys3(SYS_READ, fd, buf.as_mut_ptr() as u64, buf.len() as u64)
}

pub fn write_res(fd: u64, buf: &[u8]) -> u64 {
    sys3(SYS_WRITE, fd, buf.as_ptr() as u64, buf.len() as u64)
}

pub fn wait(pid: u64) -> u64 {
    sys3(SYS_WAIT, pid, 0, 0)
}

pub fn info(buf: &mut [u8]) -> u64 {
    sys3(SYS_INFO, buf.as_mut_ptr() as u64, buf.len() as u64, 0)
}

pub fn num_str(mut n: u64, out: &mut [u8; 20]) -> usize {
    if n == 0 {
        out[19] = b'0';
        return 1;
    }
    let mut i = 20;
    while n > 0 {
        i -= 1;
        out[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    20 - i
}

pub fn putnum(n: u64) {
    let mut digits = [0u8; 20];
    let nd = num_str(n, &mut digits);
    write(1, &digits[20 - nd..]);
}

pub fn exit(code: u64) -> ! {
    unsafe {
        asm!(
            "int 0x80",
            in("rax") SYS_EXIT,
            in("rdi") code,
            options(noreturn, nostack)
        );
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    exit(3)
}
