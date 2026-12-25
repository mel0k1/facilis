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
pub const SYS_BRK: u64 = 12;
pub const SYS_EXECVE: u64 = 59;
pub const SYS_SOCKET: u64 = 41;
pub const SYS_CONNECT: u64 = 42;
pub const SYS_SENDTO: u64 = 43;
pub const SYS_RECVFROM: u64 = 44;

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

pub fn raw6(num: u64, a1: u64, a2: u64, a3: u64, a4: u64, a5: u64, a6: u64) -> u64 {
    let ret;
    unsafe {
        asm!(
            "syscall",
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

fn sys6(num: u64, a1: u64, a2: u64, a3: u64, a4: u64, a5: u64, a6: u64) -> u64 {
    let ret;
    unsafe {
        asm!(
            "syscall",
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

    if (ret as i64) < 0 && ret != u64::MAX {
        set_errno((-(ret as i64)) as i32);
        return u64::MAX;
    }
    ret
}

pub const EPERM: i32 = 1;
pub const ENOENT: i32 = 2;
pub const ESRCH: i32 = 3;
pub const EIO: i32 = 5;
pub const EBADF: i32 = 9;
pub const ECHILD: i32 = 10;
pub const EAGAIN: i32 = 11;
pub const ENOMEM: i32 = 12;
pub const EACCES: i32 = 13;
pub const EFAULT: i32 = 14;
pub const EEXIST: i32 = 17;
pub const EINVAL: i32 = 22;
pub const ESPIPE: i32 = 29;
pub const EPIPE: i32 = 32;

static mut ERRNO: i32 = 0;

pub fn errno() -> i32 {
    unsafe { core::ptr::addr_of!(ERRNO).read() }
}

pub fn set_errno(e: i32) {
    unsafe { core::ptr::addr_of_mut!(ERRNO).write(e) }
}

pub fn is_err(r: u64) -> bool {
    r == u64::MAX
}

pub fn strerror(e: i32) -> &'static str {
    match e {
        EPERM => "Permission denied",
        ENOENT => "No such file or directory",
        ESRCH => "No such process",
        EIO => "I/O error",
        EBADF => "Bad file descriptor",
        ECHILD => "No child processes",
        EAGAIN => "Resource temporarily unavailable",
        ENOMEM => "Cannot allocate memory",
        EACCES => "Permission denied",
        EFAULT => "Bad address",
        EEXIST => "File exists",
        EINVAL => "Invalid argument",
        ESPIPE => "Illegal seek",
        EPIPE => "Broken pipe",
        _ => "Unknown error",
    }
}

fn sys3(num: u64, a1: u64, a2: u64, a3: u64) -> u64 {
    sys6(num, a1, a2, a3, 0, 0, 0)
}

fn pathz(path: &[u8]) -> Option<Vec<u8>> {
    // PATH_MAX mirrors the kernel's linux block; the old 64-byte cap is gone
    if path.is_empty() || path.len() >= 4096 {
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

pub const SYS_READV: u64 = 19;
pub const SYS_WRITEV: u64 = 20;
const IOV_MAX: usize = 16;

pub fn writev(fd: u64, iovs: &[&[u8]]) -> u64 {
    if iovs.len() > IOV_MAX {
        set_errno(EINVAL);
        return u64::MAX;
    }
    let mut arr = [0u64; IOV_MAX * 2];
    for (i, b) in iovs.iter().enumerate() {
        arr[i * 2] = b.as_ptr() as u64;
        arr[i * 2 + 1] = b.len() as u64;
    }
    sys6(SYS_WRITEV, fd, arr.as_ptr() as u64, iovs.len() as u64, 0, 0, 0)
}

pub fn readv(fd: u64, bufs: &mut [&mut [u8]]) -> u64 {
    if bufs.len() > IOV_MAX {
        set_errno(EINVAL);
        return u64::MAX;
    }
    let mut arr = [0u64; IOV_MAX * 2];
    for (i, b) in bufs.iter_mut().enumerate() {
        arr[i * 2] = b.as_mut_ptr() as u64;
        arr[i * 2 + 1] = b.len() as u64;
    }
    sys6(SYS_READV, fd, arr.as_ptr() as u64, bufs.len() as u64, 0, 0, 0)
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

pub fn poll(fds: &mut [u64], timeout_ms: u64) -> u64 {
    let ptr = fds.as_mut_ptr() as u64;
    sys3(4135, ptr, fds.len() as u64, timeout_ms)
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

pub const SYS_GETPPID: u64 = 110;
pub const SYS_MKNOD: u64 = 133;
pub const S_IFIFO: u64 = 0x1000;

pub fn getppid() -> u64 {
    sys3(SYS_GETPPID, 0, 0, 0)
}

pub fn mknod(path: &[u8], mode: u64) -> u64 {
    match pathz(path) {
        Some(p) => sys3(SYS_MKNOD, p.as_ptr() as u64, mode, 0),
        None => u64::MAX,
    }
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

// sockets: kind 1 = TCP, 2 = UDP (port = udp bind port, 0 = ephemeral),
// 3 = ICMP echo (port = ident, pid by convention); returns a socket fd
pub fn socket(kind: u64, port: u64) -> u64 {
    sys3(SYS_SOCKET, kind, port, 0)
}

pub fn connect(fd: u64, ip: u32, port: u16) -> u64 {
    sys3(SYS_CONNECT, fd, ip as u64, port as u64)
}

pub fn sendto(fd: u64, data: &[u8], ip: u32, port: u16) -> u64 {
    sys6(
        SYS_SENDTO,
        fd,
        data.as_ptr() as u64,
        data.len() as u64,
        ip as u64,
        port as u64,
        0,
    )
}

// buf gets the datagram, aux[0..4] the sender ip (big-endian packed),
// aux[4..6] the sender port (big-endian)
pub fn recvfrom(fd: u64, buf: &mut [u8], aux: &mut [u8; 6]) -> u64 {
    sys6(
        SYS_RECVFROM,
        fd,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
        aux.as_mut_ptr() as u64,
        (&aux[4] as *const u8 as u64),
        0,
    )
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

// replace the current image with the program blob at path: on success this
// call never returns, the new image starts at its entry with the argv below
// (argv[0] is the program name); the fd table and pid/pgid carry over
pub fn execve(path: &[u8], argv: &[&[u8]], env: &[&[u8]]) -> u64 {
    let mut blob = Vec::new();
    blob.extend_from_slice(path);
    blob.push(0);
    let path_ptr = blob.as_ptr() as u64;
    // one buffer: all strings first, then the two pointer arrays with
    // absolute addresses into the same buffer; the capacity is exact so
    // no realloc can move the strings out from under the pointers
    let total: usize = argv.iter().chain(env.iter()).map(|x| x.len() + 1).sum::<usize>()
        + (argv.len() + 1) * 8
        + (env.len() + 1) * 8;
    let mut buf = Vec::with_capacity(total);
    for item in argv {
        buf.extend_from_slice(item);
        buf.push(0);
    }
    for item in env {
        buf.extend_from_slice(item);
        buf.push(0);
    }
    let base = buf.as_ptr() as u64;
    let mut cursor = base;
    let mut argv_ptrs = Vec::new();
    for item in argv {
        argv_ptrs.push(cursor);
        cursor += (item.len() + 1) as u64;
    }
    let mut env_ptrs = Vec::new();
    for item in env {
        env_ptrs.push(cursor);
        cursor += (item.len() + 1) as u64;
    }
    let argv_ptr = base + buf.len() as u64;
    for p in &argv_ptrs {
        buf.extend_from_slice(&p.to_le_bytes());
    }
    buf.extend_from_slice(&0u64.to_le_bytes());
    let env_ptr = base + buf.len() as u64;
    for p in &env_ptrs {
        buf.extend_from_slice(&p.to_le_bytes());
    }
    buf.extend_from_slice(&0u64.to_le_bytes());
    let r = sys6(SYS_EXECVE, path_ptr, argv_ptr, env_ptr, 0, 0, 0);
    drop(buf);
    r
}

pub fn wait(pid: u64) -> u64 {
    sys3(F_WAIT, pid, 0, 0)
}

pub fn fork() -> u64 {
    sys6(F_FORK, 0, 0, 0, 0, 0, 0)
}

pub fn setpgid(pid: u64, pgid: u64) -> u64 {
    sys3(F_SETPGID, pid, pgid, 0)
}

pub fn getpgid(pid: u64) -> u64 {
    sys3(F_GETPGID, pid, 0, 0)
}

pub fn setsid() -> u64 {
    sys3(F_SETSID, 0, 0, 0)
}

pub fn tcsetpgrp(pgid: u64) -> u64 {
    sys3(F_TCSETPGRP, pgid, 0, 0)
}

pub fn tcgetpgrp() -> u64 {
    sys3(F_TCGETPGRP, 0, 0, 0)
}

pub fn mount(dev: u64, path: &[u8]) -> u64 {
    sys6(F_MOUNT, dev, path.as_ptr() as u64, path.len() as u64, 0, 0, 0)
}

pub fn umount(path: &[u8]) -> u64 {
    sys3(F_UMOUNT, path.as_ptr() as u64, path.len() as u64, 0)
}

pub fn mount_ram(path: &[u8]) -> u64 {
    sys3(F_RAMMOUNT, path.as_ptr() as u64, path.len() as u64, 0)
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

// number of tasks blocked on the condition variable; for deterministic
// handshakes in tests (wait until every waiter is asleep, then signal).
pub fn cv_waiters(hcv: u64) -> u64 {
    sys3(4137, hcv, 0, 0)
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
            "syscall",
            in("rax") SYS_EXIT,
            in("rdi") code,
            options(noreturn, nostack)
        );
    }
}

pub const PROT_READ: u64 = 1;
pub const PROT_WRITE: u64 = 2;
pub const PROT_EXEC: u64 = 4;

pub const MAP_SHARED: u64 = 1;
pub const POLLIN: u64 = 1;
pub const MAP_PRIVATE: u64 = 2;

pub fn mmap(addr: u64, len: u64, prot: u64) -> u64 {
    mmap_f(addr, len, prot, 0)
}

pub fn mmap_f(addr: u64, len: u64, prot: u64, flags: u64) -> u64 {
    sys6(9, addr, len, prot, flags, 0, 0)
}

pub fn mmap_file(addr: u64, len: u64, prot: u64, fd: u64, off: u64) -> u64 {
    sys6(9, addr, len, prot, 0, fd, off)
}

pub fn msync(addr: u64, len: u64, flags: u64) -> u64 {
    sys3(4136, addr, len, flags)
}

pub fn mmap_file_flags(addr: u64, len: u64, prot: u64, flags: u64, fd: u64, off: u64) -> u64 {
    sys6(9, addr, len, prot, flags, fd, off)
}

pub fn mprotect(addr: u64, len: u64, prot: u64) -> u64 {
    sys3(10, addr, len, prot)
}

pub fn munmap(addr: u64, len: u64) -> u64 {
    sys3(11, addr, len, 0)
}

pub const HEAP_START: u64 = 0x5000_0000;
pub const HEAP_LIMIT: u64 = HEAP_START + 2 * 1024 * 1024;
const HDR_SZ: u64 = 16;

pub fn brk(addr: u64) -> u64 {
    sys3(SYS_BRK, addr, 0, 0)
}

pub fn sbrk(n: i64) -> i64 {
    let cur = brk(0);
    if n == 0 {
        return cur as i64;
    }
    let new = (cur as i64).wrapping_add(n);
    if brk(new as u64) == new as u64 {
        cur as i64
    } else {
        -1
    }
}

unsafe fn rd_hdr(p: u64) -> (u64, u64) {
    let q = p as *const u64;
    (*q, *q.add(1))
}

unsafe fn wr_hdr(p: u64, size: u64, free: u64) {
    let q = p as *mut u64;
    q.write(size);
    q.add(1).write(free);
}

pub fn malloc(sz: u64) -> *mut u8 {
    let need = (sz + 15) & !15;
    let mut cur = HEAP_START;
    let t = brk(0);
    while cur + HDR_SZ <= t {
        let (size, free) = unsafe { rd_hdr(cur) };
        if free == 1 && size >= need {
            if size >= need + HDR_SZ + 16 {
                unsafe { wr_hdr(cur + HDR_SZ + need, size - need - HDR_SZ, 1) };
                unsafe { wr_hdr(cur, need, 0) };
            } else {
                unsafe { wr_hdr(cur, size, 0) };
            }
            return (cur + HDR_SZ) as *mut u8;
        }
        cur = cur.wrapping_add(HDR_SZ.wrapping_add(size));
        if cur < HEAP_START {
            break;
        }
    }
    if cur.wrapping_add(HDR_SZ.wrapping_add(need)) > HEAP_LIMIT {
        return core::ptr::null_mut();
    }
    let new_top = (cur + HDR_SZ + need + 4095) & !4095;
    if brk(new_top) != new_top {
        return core::ptr::null_mut();
    }
    unsafe { wr_hdr(cur, need, 0) };
    let rem = new_top - (cur + HDR_SZ + need);
    if rem >= HDR_SZ + 16 {
        unsafe { wr_hdr(cur + HDR_SZ + need, rem - HDR_SZ, 1) };
    }
    (cur + HDR_SZ) as *mut u8
}

pub fn free(p: *mut u8) {
    let pa = p as u64;
    if pa <= HEAP_START || pa >= HEAP_LIMIT {
        return;
    }
    let cur = pa - HDR_SZ;
    let (size, _) = unsafe { rd_hdr(cur) };
    if size == 0 || size > HEAP_LIMIT - HEAP_START {
        return;
    }
    unsafe { wr_hdr(cur, size, 1) };
    let mut c = cur;
    loop {
        let t = brk(0);
        let (sz, _) = unsafe { rd_hdr(c) };
        let nxt = c + HDR_SZ + sz;
        if nxt + HDR_SZ > t {
            break;
        }
        let (nsz, nfr) = unsafe { rd_hdr(nxt) };
        if nfr != 1 {
            break;
        }
        unsafe { wr_hdr(c, sz + HDR_SZ + nsz, 1) };
    }
}

pub fn calloc(n: u64, sz: u64) -> *mut u8 {
    let total = match n.checked_mul(sz) {
        Some(v) => v,
        None => return core::ptr::null_mut(),
    };
    let p = malloc(total);
    if !p.is_null() {
        unsafe { core::ptr::write_bytes(p, 0, total as usize) };
    }
    p
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    exit(3)
}

const F_SIGACTION: u64 = FABI + 27;
const F_SIGRETURN: u64 = FABI + 29;
const F_FORK: u64 = FABI + 30;
const F_KILL: u64 = FABI + 28;
const F_SETPGID: u64 = FABI + 32;
const F_GETPGID: u64 = FABI + 33;
const F_SETSID: u64 = FABI + 34;
const F_TCSETPGRP: u64 = FABI + 35;
const F_TCGETPGRP: u64 = FABI + 36;
const F_SIGQUEUE: u64 = FABI + 37;
const F_UMOUNT: u64 = FABI + 38;
const F_MOUNT: u64 = FABI + 31;
const F_RAMMOUNT: u64 = FABI + 42;

core::arch::global_asm!(
    ".text",
    ".global __vulgaris_sigtramp",
    "__vulgaris_sigtramp:",
    "mov rdi, [rsp]",
    "mov eax, {num}",
    "syscall",
    num = const F_SIGRETURN,
);

unsafe extern "C" {
    fn __vulgaris_sigtramp();
}

pub const SIGINT: u64 = 2;
pub const SIGUSR1: u64 = 10;
pub const SA_RESTART: u64 = 1;
pub const EINTR: u64 = 0xFFFF_FFFF_FFFF_FFFC;

pub fn sigaction(sig: u64, handler: usize) -> u64 {
    raw6(F_SIGACTION, sig, handler as u64, __vulgaris_sigtramp as usize as u64, 0, 0, 0)
}

pub fn sigaction_f(sig: u64, handler: usize, flags: u64) -> u64 {
    raw6(F_SIGACTION, sig, handler as u64, __vulgaris_sigtramp as usize as u64, flags, 0, 0)
}

pub fn kill(pid: u64, sig: u64) -> u64 {
    sys3(F_KILL, pid, sig, 0)
}

pub fn sigqueue(pid: u64, sig: u64, value: u64) -> u64 {
    sys3(F_SIGQUEUE, pid, sig, value)
}

pub const SIGUSR2: u64 = 12;
pub const SIGCHLD: u64 = 17;
pub const SIG_BLOCK: u64 = 0;
pub const SIG_UNBLOCK: u64 = 1;
pub const SIG_SETMASK: u64 = 2;
pub const SS_ONSTACK: u32 = 1;
pub const SS_DISABLE: u32 = 2;

pub fn sigprocmask(how: u64, set: u64) -> u64 {
    let mut oldset = 0u64;
    let mut newset = set.to_le_bytes();
    sys6(
        14,
        how,
        &mut newset as *mut _ as u64,
        &mut oldset as *mut u64 as u64,
        8,
        0,
        0,
    );
    oldset
}

pub fn sigaltstack(sp: u64, size: u64) -> u64 {
    sigaltstack_old(sp, size, core::ptr::null_mut())
}

pub fn sigaltstack_old(sp: u64, size: u64, old: *mut [u8; 24]) -> u64 {
    let mut buf = [0u8; 24];
    buf[0..8].copy_from_slice(&sp.to_le_bytes());
    buf[16..24].copy_from_slice(&size.to_le_bytes());
    sys3(131, &mut buf as *mut _ as u64, old as u64, 0)
}

pub fn wait_nohang(pid: u64) -> u64 {
    sys3(F_WAIT, pid, 1, 0)
}

pub fn fsync(fd: u64) -> u64 {
    sys3(74, fd, 0, 0)
}
