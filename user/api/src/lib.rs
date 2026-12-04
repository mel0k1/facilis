#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::arch::asm;
use core::panic::PanicInfo;

struct Bump;

static mut HEAP: [u8; 65536] = [0; 65536];
static mut POS: usize = 0;

unsafe impl GlobalAlloc for Bump {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let pos_ptr = core::ptr::addr_of_mut!(POS);
        let heap_ptr = core::ptr::addr_of_mut!(HEAP) as *mut u8;
        let pos = *pos_ptr;
        let aligned = (pos + l.align() - 1) & !(l.align() - 1);
        if aligned + l.size() > HEAP.len() {
            return core::ptr::null_mut();
        }
        *pos_ptr = aligned + l.size();
        heap_ptr.add(aligned)
    }
    unsafe fn dealloc(&self, _p: *mut u8, _l: Layout) {}
}

#[global_allocator]
static ALLOC: Bump = Bump;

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
pub const SYS_OPEN: u64 = 17;
pub const SYS_MKDIR: u64 = 18;
pub const SYS_SPAWNE: u64 = 19;
pub const SYS_UNLINK: u64 = 20;
pub const SYS_RMDIR: u64 = 21;
pub const SYS_RENAME: u64 = 22;
pub const SYS_CACHESTAT: u64 = 23;
pub const SYS_SEM_CREATE: u64 = 24;
pub const SYS_SEM_WAIT: u64 = 25;
pub const SYS_SEM_POST: u64 = 26;
pub const SYS_CV_CREATE: u64 = 27;
pub const SYS_CV_WAIT: u64 = 28;
pub const SYS_CV_SIGNAL: u64 = 29;
pub const SYS_CV_BROADCAST: u64 = 30;
pub const SYS_RMTREE: u64 = 31;

pub const FD_CLOSED: u64 = 0;
pub const FD_KEYBOARD: u64 = 1;
pub const FD_CONSOLE: u64 = 2;
pub const FD_PIPE: u64 = 3;
pub const FD_FILE: u64 = 4;

pub const MODE_RDONLY: u64 = 0;
pub const MODE_WRONLY: u64 = 1;
pub const MODE_RDWR: u64 = 2;
pub const O_CREAT: u64 = 4;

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

pub fn open(path: &[u8], flags: u64) -> u64 {
    sys3(SYS_OPEN, path.as_ptr() as u64, path.len() as u64, flags)
}

pub fn mkdir(path: &[u8]) -> u64 {
    sys3(SYS_MKDIR, path.as_ptr() as u64, path.len() as u64, 0)
}

pub fn spawnex(name: &[u8], args: &[&[u8]]) -> u64 {
    let mut blob: Vec<u8> = Vec::new();
    for a in args {
        blob.extend_from_slice(a);
        blob.push(0);
    }
    blob.push(0);
    sys3(
        SYS_SPAWNE,
        name.as_ptr() as u64,
        name.len() as u64,
        blob.as_ptr() as u64 | ((blob.len() as u64) << 48),
    )
}

pub fn unlink(path: &[u8]) -> u64 {
    sys3(SYS_UNLINK, path.as_ptr() as u64, path.len() as u64, 0)
}

pub fn rmdir(path: &[u8]) -> u64 {
    sys3(SYS_RMDIR, path.as_ptr() as u64, path.len() as u64, 0)
}

pub fn rename(old: &[u8], new: &[u8]) -> u64 {
    sys3(
        SYS_RENAME,
        old.as_ptr() as u64 | ((old.len() as u64) << 48),
        new.as_ptr() as u64 | ((new.len() as u64) << 48),
        0,
    )
}

pub fn cachestat(buf: &mut [u8; 24]) -> u64 {
    sys3(SYS_CACHESTAT, buf.as_mut_ptr() as u64, 0, 0)
}

pub fn sem_create(init: u64) -> u64 {
    sys3(SYS_SEM_CREATE, init, 0, 0)
}

pub fn sem_wait(h: u64) -> u64 {
    sys3(SYS_SEM_WAIT, h, 0, 0)
}

pub fn sem_post(h: u64) -> u64 {
    sys3(SYS_SEM_POST, h, 0, 0)
}

pub fn cv_create() -> u64 {
    sys3(SYS_CV_CREATE, 0, 0, 0)
}

pub fn cv_wait(hcv: u64, hsem: u64) -> u64 {
    sys3(SYS_CV_WAIT, hcv, hsem, 0)
}

pub fn cv_signal(hcv: u64) -> u64 {
    sys3(SYS_CV_SIGNAL, hcv, 0, 0)
}

pub fn cv_broadcast(hcv: u64) -> u64 {
    sys3(SYS_CV_BROADCAST, hcv, 0, 0)
}

pub fn rmtree(path: &[u8]) -> u64 {
    sys3(SYS_RMTREE, path.as_ptr() as u64, path.len() as u64, 0)
}

pub fn parse_u64(bytes: &[u8]) -> u64 {
    let mut v: u64 = 0;
    for b in bytes {
        if *b < b'0' || *b > b'9' {
            break;
        }
        v = v * 10 + (*b - b'0') as u64;
    }
    v
}

pub fn args(argc: u64, argv: *const *const u8) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for i in 0..argc as usize {
        unsafe {
            let p = *argv.add(i);
            if p.is_null() {
                break;
            }
            let mut len = 0usize;
            while *p.add(len) != 0 {
                len += 1;
            }
            let bytes = core::slice::from_raw_parts(p, len);
            out.push(bytes.to_vec());
        }
    }
    out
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
