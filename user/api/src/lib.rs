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

pub const SYS_READ: u64 = 0;
pub const SYS_WRITE: u64 = 1;
pub const SYS_OPEN: u64 = 2;
pub const SYS_CLOSE: u64 = 3;
pub const SYS_LSEEK: u64 = 8;
pub const SYS_PREAD: u64 = 17;
pub const SYS_PWRITE: u64 = 18;
pub const SYS_PIPE: u64 = 22;
pub const SYS_DUP: u64 = 32;
pub const SYS_GETPID: u64 = 39;
pub const SYS_EXIT: u64 = 60;
pub const SYS_RENAME: u64 = 82;
pub const SYS_MKDIR: u64 = 83;
pub const SYS_RMDIR: u64 = 84;
pub const SYS_LINK: u64 = 86;
pub const SYS_UNLINK: u64 = 87;

pub const FABI: u64 = 4096;
pub const F_SPAWN: u64 = FABI;
pub const F_SPAWNE: u64 = FABI + 1;
pub const F_SPAWNIN: u64 = FABI + 2;
pub const F_WAIT: u64 = FABI + 3;
pub const F_INFO: u64 = FABI + 4;
pub const F_CLOCK: u64 = FABI + 5;
pub const F_SLEEP: u64 = FABI + 6;
pub const F_YIELD: u64 = FABI + 7;
pub const F_FDINFO: u64 = FABI + 8;
pub const F_LIST: u64 = FABI + 9;
pub const F_READFILE: u64 = FABI + 10;
pub const F_CACHESTAT: u64 = FABI + 11;
pub const F_SEM_CREATE: u64 = FABI + 12;
pub const F_SEM_WAIT: u64 = FABI + 13;
pub const F_SEM_POST: u64 = FABI + 14;
pub const F_CV_CREATE: u64 = FABI + 15;
pub const F_CV_WAIT: u64 = FABI + 16;
pub const F_CV_SIGNAL: u64 = FABI + 17;
pub const F_CV_BROADCAST: u64 = FABI + 18;
pub const F_RMTREE: u64 = FABI + 19;
pub const F_MUTEX_CREATE: u64 = FABI + 20;
pub const F_MUTEX_LOCK: u64 = FABI + 21;
pub const F_MUTEX_UNLOCK: u64 = FABI + 22;
pub const F_MUTEX_TRYLOCK: u64 = FABI + 23;
pub const F_TASKSTAT: u64 = FABI + 24;
pub const F_SPAWNADV: u64 = FABI + 25;
pub const F_FRAMESTAT: u64 = FABI + 26;

pub const FD_CLOSED: u64 = 0;
pub const FD_KEYBOARD: u64 = 1;
pub const FD_CONSOLE: u64 = 2;
pub const FD_PIPE: u64 = 3;
pub const FD_FILE: u64 = 4;

pub const MODE_RDONLY: u64 = 0;
pub const MODE_WRONLY: u64 = 1;
pub const MODE_RDWR: u64 = 2;
pub const O_CREAT: u64 = 0x40;

pub const SEEK_SET: u64 = 0;
pub const SEEK_CUR: u64 = 1;
pub const SEEK_END: u64 = 2;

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

fn sys6(num: u64, a1: u64, a2: u64, a3: u64, a4: u64, a5: u64, a6: u64) -> u64 {
    let ret;
    unsafe {
        asm!(
            "int 0x80",
            inlateout("rax") num => ret,
            in("rdi") a1,
            in("rsi") a2,
            in("rdx") a3,
            in("r10") a4,
            in("r8") a5,
            in("r9") a6,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack)
        );
    }
    ret
}

fn sys3(num: u64, a1: u64, a2: u64, a3: u64) -> u64 {
    sys6(num, a1, a2, a3, 0, 0, 0)
}

fn pathz(path: &[u8]) -> Option<Vec<u8>> {
    if path.is_empty() || path.len() >= 64 {
        return None;
    }
    let mut v = Vec::with_capacity(path.len() + 1);
    v.extend_from_slice(path);
    v.push(0);
    Some(v)
}

pub fn write(fd: u64, buf: &[u8]) -> u64 {
    sys3(SYS_WRITE, fd, buf.as_ptr() as u64, buf.len() as u64)
}

pub fn puts(s: &str) {
    write(1, s.as_bytes());
}

pub fn read(buf: &mut [u8]) -> u64 {
    sys3(SYS_READ, 0, buf.as_mut_ptr() as u64, buf.len() as u64)
}

pub fn read_fd(fd: u64, buf: &mut [u8]) -> u64 {
    sys3(SYS_READ, fd, buf.as_mut_ptr() as u64, buf.len() as u64)
}

pub fn write_res(fd: u64, buf: &[u8]) -> u64 {
    sys3(SYS_WRITE, fd, buf.as_ptr() as u64, buf.len() as u64)
}

pub fn pread(fd: u64, buf: &mut [u8], offset: u64) -> u64 {
    sys6(
        SYS_PREAD,
        fd,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
        offset,
        0,
        0,
    )
}

pub fn pwrite(fd: u64, buf: &[u8], offset: u64) -> u64 {
    sys6(
        SYS_PWRITE,
        fd,
        buf.as_ptr() as u64,
        buf.len() as u64,
        offset,
        0,
        0,
    )
}

pub fn lseek(fd: u64, off: u64, whence: u64) -> u64 {
    sys3(SYS_LSEEK, fd, off, whence)
}

pub fn open(path: &[u8], flags: u64) -> u64 {
    match pathz(path) {
        Some(p) => sys6(SYS_OPEN, p.as_ptr() as u64, flags, 0, 0, 0, 0),
        None => u64::MAX,
    }
}

pub fn close(fd: u64) -> u64 {
    sys3(SYS_CLOSE, fd, 0, 0)
}

pub fn dup(fd: u64) -> u64 {
    sys3(SYS_DUP, fd, 0, 0)
}

pub fn pipe2() -> (u64, u64) {
    let mut out = [0u8; 16];
    let r = sys6(SYS_PIPE, out.as_mut_ptr() as u64, 0, 0, 0, 0, 0);
    if r == u64::MAX {
        return (0, 0);
    }
    let rd = u64::from_le_bytes(out[0..8].try_into().unwrap_or([0; 8]));
    let wr = u64::from_le_bytes(out[8..16].try_into().unwrap_or([0; 8]));
    (rd, wr)
}

pub fn getpid() -> u64 {
    sys3(SYS_GETPID, 0, 0, 0)
}

pub fn clock(buf: &mut [u8]) -> u64 {
    sys3(F_CLOCK, buf.as_mut_ptr() as u64, buf.len() as u64, 0)
}

pub fn sleep(ms: u64) -> u64 {
    sys3(F_SLEEP, ms, 0, 0)
}

pub fn yield_now() -> u64 {
    sys3(F_YIELD, 0, 0, 0)
}

pub fn spawn(name: &[u8]) -> u64 {
    sys3(F_SPAWN, name.as_ptr() as u64, name.len() as u64, 0)
}

pub fn spawn_in(name: &[u8], handle: u64, mode: u64) -> u64 {
    sys3(
        F_SPAWNIN,
        name.as_ptr() as u64,
        name.len() as u64,
        handle | (mode << 32),
    )
}

pub fn fdinfo(fd: u64) -> u64 {
    sys3(F_FDINFO, fd, 0, 0)
}

pub fn list(path: &[u8], buf: &mut [u8]) -> u64 {
    sys3(
        F_LIST,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64 | ((buf.len() as u64) << 48),
    )
}

pub fn readfile(path: &[u8], buf: &mut [u8]) -> u64 {
    sys3(
        F_READFILE,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64 | ((buf.len() as u64) << 48),
    )
}

pub fn mkdir(path: &[u8]) -> u64 {
    match pathz(path) {
        Some(p) => sys6(SYS_MKDIR, p.as_ptr() as u64, 0, 0, 0, 0, 0),
        None => u64::MAX,
    }
}

pub fn rmdir(path: &[u8]) -> u64 {
    match pathz(path) {
        Some(p) => sys6(SYS_RMDIR, p.as_ptr() as u64, 0, 0, 0, 0, 0),
        None => u64::MAX,
    }
}

pub fn unlink(path: &[u8]) -> u64 {
    match pathz(path) {
        Some(p) => sys6(SYS_UNLINK, p.as_ptr() as u64, 0, 0, 0, 0, 0),
        None => u64::MAX,
    }
}

pub fn link(old: &[u8], new: &[u8]) -> u64 {
    match (pathz(old), pathz(new)) {
        (Some(o), Some(n)) => sys6(SYS_LINK, o.as_ptr() as u64, n.as_ptr() as u64, 0, 0, 0, 0),
        _ => u64::MAX,
    }
}

pub fn rename(old: &[u8], new: &[u8]) -> u64 {
    match (pathz(old), pathz(new)) {
        (Some(o), Some(n)) => sys6(SYS_RENAME, o.as_ptr() as u64, n.as_ptr() as u64, 0, 0, 0, 0),
        _ => u64::MAX,
    }
}

pub fn rmtree(path: &[u8]) -> u64 {
    sys3(F_RMTREE, path.as_ptr() as u64, path.len() as u64, 0)
}

pub fn spawnex(name: &[u8], args: &[&[u8]]) -> u64 {
    let mut blob: Vec<u8> = Vec::new();
    for a in args {
        blob.extend_from_slice(a);
        blob.push(0);
    }
    blob.push(0);
    sys3(
        F_SPAWNE,
        name.as_ptr() as u64,
        name.len() as u64,
        blob.as_ptr() as u64 | ((blob.len() as u64) << 48),
    )
}

pub fn wait(pid: u64) -> u64 {
    sys3(F_WAIT, pid, 0, 0)
}

pub fn info(buf: &mut [u8]) -> u64 {
    sys3(F_INFO, buf.as_mut_ptr() as u64, buf.len() as u64, 0)
}

pub fn cachestat(buf: &mut [u8; 24]) -> u64 {
    sys3(F_CACHESTAT, buf.as_mut_ptr() as u64, 0, 0)
}

pub fn sem_create(init: u64) -> u64 {
    sys3(F_SEM_CREATE, init, 0, 0)
}

pub fn sem_wait(h: u64) -> u64 {
    sys3(F_SEM_WAIT, h, 0, 0)
}

pub fn sem_post(h: u64) -> u64 {
    sys3(F_SEM_POST, h, 0, 0)
}

pub fn cv_create() -> u64 {
    sys3(F_CV_CREATE, 0, 0, 0)
}

pub fn cv_wait(hcv: u64, hsem: u64) -> u64 {
    sys3(F_CV_WAIT, hcv, hsem, 0)
}

pub fn cv_signal(hcv: u64) -> u64 {
    sys3(F_CV_SIGNAL, hcv, 0, 0)
}

pub fn cv_broadcast(hcv: u64) -> u64 {
    sys3(F_CV_BROADCAST, hcv, 0, 0)
}

pub fn mutex_create() -> u64 {
    sys3(F_MUTEX_CREATE, 0, 0, 0)
}

pub fn mutex_lock(h: u64) -> u64 {
    sys3(F_MUTEX_LOCK, h, 0, 0)
}

pub fn mutex_unlock(h: u64) -> u64 {
    sys3(F_MUTEX_UNLOCK, h, 0, 0)
}

pub fn mutex_trylock(h: u64) -> u64 {
    sys3(F_MUTEX_TRYLOCK, h, 0, 0)
}

pub fn taskstat() -> (u64, u64) {
    let v = sys3(F_TASKSTAT, 0, 0, 0);
    (v >> 32, v & 0xFFFF_FFFF)
}

pub fn spawn_adv(name: &[u8], args: &[&[u8]], handle: u64, mode: u64) -> u64 {
    let mut blob: Vec<u8> = Vec::new();
    for a in args {
        blob.extend_from_slice(a);
        blob.push(0);
    }
    blob.push(0);
    sys6(
        F_SPAWNADV,
        name.as_ptr() as u64,
        name.len() as u64,
        blob.as_ptr() as u64 | ((blob.len() as u64) << 48),
        handle | (mode << 32),
        0,
        0,
    )
}

pub fn framestat() -> (u64, u64) {
    let v = sys3(F_FRAMESTAT, 0, 0, 0);
    (v >> 32, v & 0xFFFF_FFFF)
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
