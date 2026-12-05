//! cward: the thin libc-ABI layer over facilis, the "c-ward" promise from
//! the README. plain linux-number calls go straight through (read, write,
//! open/openat, close, lseek, pread64/pwrite64, brk-backed malloc, exit,
//! getpid, clock_gettime, sched_yield); anything that needs our own
//! semantics is translated here instead of leaking the 4096+ block into C.
#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use simplex_api as api;

// errno values (posix numbers, matching what the kernel returns negated)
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

const SYS_READ: u64 = 0;
const SYS_WRITE: u64 = 1;
const SYS_OPEN: u64 = 2;
const SYS_CLOSE: u64 = 3;
const SYS_LSEEK: u64 = 8;
const SYS_BRK: u64 = 12;
const SYS_PREAD64: u64 = 17;
const SYS_PWRITE64: u64 = 18;
const SYS_PIPE: u64 = 22;
const SYS_DUP: u64 = 32;
const SYS_EXIT: u64 = 60;
const SYS_MKDIR: u64 = 83;
const SYS_RMDIR: u64 = 84;
const SYS_UNLINK: u64 = 87;

const AT_FDCWD: u64 = (-100i64) as u64;
const SYS_OPENAT: u64 = 257;
const SYS_CLOCK_GETTIME: u64 = 228;
const SYS_SCHED_YIELD: u64 = 24;
const SYS_GETTID: u64 = 186;
const SYS_GETPID: u64 = 39;
const SYS_NANOSLEEP: u64 = 35;

const O_RDONLY: u64 = 0;
const O_WRONLY: u64 = 1;
const O_RDWR: u64 = 2;
const O_CREAT: u64 = 0x40;

#[no_mangle]
pub unsafe extern "C" fn __errno_location() -> *mut i32 {
    core::ptr::addr_of_mut!(ERRNO)
}

fn set_errno(e: i32) {
    unsafe { core::ptr::addr_of_mut!(ERRNO).write(e) }
}

/// C-ABI syscall: kernel returns negated errno codes; C sees -1 + errno
unsafe fn c6(num: u64, a1: u64, a2: u64, a3: u64, a4: u64, a5: u64, a6: u64) -> i64 {
    let r = api::raw6(num, a1, a2, a3, a4, a5, a6) as i64;
    if r < 0 {
        set_errno((-(r)) as i32);
        -1
    } else {
        r
    }
}

// ---------- stdio ----------

#[no_mangle]
pub unsafe extern "C" fn write(fd: i32, buf: *const u8, len: usize) -> isize {
    c6(SYS_WRITE, fd as u64, buf as u64, len as u64, 0, 0, 0) as isize
}

#[no_mangle]
pub unsafe extern "C" fn read(fd: i32, buf: *mut u8, len: usize) -> isize {
    c6(SYS_READ, fd as u64, buf as u64, len as u64, 0, 0, 0) as isize
}

#[no_mangle]
pub unsafe extern "C" fn open(path: *const u8, flags: i32) -> i32 {
    let p = match cstr(path) {
        Some(v) => v,
        None => {
            set_errno(EFAULT);
            return -1;
        }
    };
    open_path(&p, flags, AT_FDCWD)
}

#[no_mangle]
pub unsafe extern "C" fn openat(dirfd: i32, path: *const u8, flags: i32) -> i32 {
    let p = match cstr(path) {
        Some(v) => v,
        None => {
            set_errno(EFAULT);
            return -1;
        }
    };
    open_path(&p, flags, dirfd as u64)
}

unsafe fn open_path(path: &[u8], flags: i32, dirfd: u64) -> i32 {
    let mut z: Vec<u8> = Vec::with_capacity(path.len() + 1);
    z.extend_from_slice(path);
    z.push(0);
    c6(SYS_OPENAT, dirfd, z.as_ptr() as u64, flags as u64, 0, 0, 0) as i32
}

#[no_mangle]
pub unsafe extern "C" fn close(fd: i32) -> i32 {
    c6(SYS_CLOSE, fd as u64, 0, 0, 0, 0, 0) as i32
}

#[no_mangle]
pub unsafe extern "C" fn lseek(fd: i32, off: i64, whence: i32) -> i64 {
    c6(SYS_LSEEK, fd as u64, off as u64, whence as u64, 0, 0, 0)
}

#[no_mangle]
pub unsafe extern "C" fn pread64(fd: i32, buf: *mut u8, len: usize, off: i64) -> isize {
    c6(
        SYS_PREAD64,
        fd as u64,
        buf as u64,
        len as u64,
        off as u64,
        0,
        0,
    ) as isize
}

#[no_mangle]
pub unsafe extern "C" fn pwrite64(fd: i32, buf: *const u8, len: usize, off: i64) -> isize {
    c6(
        SYS_PWRITE64,
        fd as u64,
        buf as u64,
        len as u64,
        off as u64,
        0,
        0,
    ) as isize
}

#[no_mangle]
pub unsafe extern "C" fn dup(fd: i32) -> i32 {
    c6(SYS_DUP, fd as u64, 0, 0, 0, 0, 0) as i32
}

#[no_mangle]
pub unsafe extern "C" fn pipe(fds: *mut i32) -> i32 {
    // our SYS_PIPE takes a 16-byte buffer of two u64 handles
    let mut out = [0u8; 16];
    let r = c6(SYS_PIPE, out.as_mut_ptr() as u64, 0, 0, 0, 0, 0);
    if r < 0 {
        return -1;
    }
    let rd = i32::from_le_bytes(out[0..4].try_into().unwrap_or([0; 4]));
    let wr = i32::from_le_bytes(out[8..12].try_into().unwrap_or([0; 4]));
    *fds = rd;
    *fds.add(1) = wr;
    0
}

// ---------- heap ----------

const HEAP_START: u64 = 0x5000_0000;
const HEAP_LIMIT: u64 = HEAP_START + 2 * 1024 * 1024;
const HDR_SZ: u64 = 16;

#[no_mangle]
pub unsafe extern "C" fn sbrk(n: i64) -> i64 {
    let cur = api::raw6(SYS_BRK, 0, 0, 0, 0, 0, 0);
    if n == 0 {
        return cur as i64;
    }
    let new = (cur as i64).wrapping_add(n);
    if api::raw6(SYS_BRK, new as u64, 0, 0, 0, 0, 0) == new as u64 {
        cur as i64
    } else {
        set_errno(ENOMEM);
        -1
    }
}

// first-fit allocator over the brk region: 16-byte headers {size, free},
// split on alloc, forward coalesce on free (same layout as simplex_api)
// heap: simplex_api owns the first-fit allocator over brk (16-byte headers,
// split + forward coalesce); cward only adds the C ABI on top

#[no_mangle]
pub unsafe extern "C" fn malloc(sz: usize) -> *mut u8 {
    let p = api::malloc(sz as u64);
    if p.is_null() {
        set_errno(ENOMEM);
    }
    p
}

#[no_mangle]
pub unsafe extern "C" fn free(p: *mut u8) {
    api::free(p)
}

#[no_mangle]
pub unsafe extern "C" fn calloc(n: usize, sz: usize) -> *mut u8 {
    let p = api::calloc(n as u64, sz as u64);
    if p.is_null() {
        set_errno(ENOMEM);
    }
    p
}

#[no_mangle]
pub unsafe extern "C" fn realloc(p: *mut u8, sz: usize) -> *mut u8 {
    if p.is_null() {
        return malloc(sz);
    }
    if sz == 0 {
        free(p);
        return core::ptr::null_mut();
    }
    let pa = p as u64;
    if pa <= HEAP_START || pa >= HEAP_LIMIT {
        set_errno(EINVAL);
        return core::ptr::null_mut();
    }
    let old = *((pa - HDR_SZ) as *const u64);
    let new = malloc(sz);
    if new.is_null() {
        return core::ptr::null_mut();
    }
    let take = (old as usize).min(sz);
    core::ptr::copy_nonoverlapping(p, new, take);
    free(p);
    new
}

// ---------- process ----------

#[no_mangle]
pub unsafe extern "C" fn exit_group(code: i32) -> ! {
    api::raw6(SYS_EXIT, code as u64, 0, 0, 0, 0, 0);
    unreachable!()
}

#[no_mangle]
pub unsafe extern "C" fn getpid() -> i32 {
    api::raw6(SYS_GETPID, 0, 0, 0, 0, 0, 0) as i32
}

#[no_mangle]
pub unsafe extern "C" fn gettid() -> i32 {
    api::raw6(SYS_GETTID, 0, 0, 0, 0, 0, 0) as i32
}

#[no_mangle]
pub unsafe extern "C" fn sched_yield() -> i32 {
    api::raw6(SYS_SCHED_YIELD, 0, 0, 0, 0, 0, 0) as i32
}

#[no_mangle]
pub unsafe extern "C" fn usleep(us: u32) -> i32 {
    // our sleep is millisecond-granular and blocking
    api::raw6(
        SYS_NANOSLEEP,
        (us as u64 + 999) / 1000 + 1,
        0,
        0,
        0,
        0,
        0,
    );
    0
}

#[no_mangle]
pub unsafe extern "C" fn sleep(sec: u32) -> u32 {
    api::raw6(SYS_NANOSLEEP, sec as u64 * 1000, 0, 0, 0, 0, 0);
    0
}

const CLOCK_REALTIME: u64 = 0;
const CLOCK_MONOTONIC: u64 = 1;

#[no_mangle]
pub unsafe extern "C" fn clock_gettime(clk: i32, tp: *mut u64) -> i32 {
    if clk < 0 || tp.is_null() {
        set_errno(EINVAL);
        return -1;
    }
    let r = c6(
        SYS_CLOCK_GETTIME,
        if clk == CLOCK_MONOTONIC as i32 { 1 } else { 0 },
        tp as u64,
        0,
        0,
        0,
        0,
    );
    r as i32
}

// ---------- dirs ----------

#[no_mangle]
pub unsafe extern "C" fn mkdir(path: *const u8) -> i32 {
    c6(SYS_MKDIR, path as u64, 0, 0, 0, 0, 0) as i32
}

#[no_mangle]
pub unsafe extern "C" fn rmdir(path: *const u8) -> i32 {
    c6(SYS_RMDIR, path as u64, 0, 0, 0, 0, 0) as i32
}

#[no_mangle]
pub unsafe extern "C" fn unlink(path: *const u8) -> i32 {
    c6(SYS_UNLINK, path as u64, 0, 0, 0, 0, 0) as i32
}

// ---------- misc ----------

#[no_mangle]
pub unsafe extern "C" fn strlen(mut s: *const u8) -> usize {
    let mut n = 0usize;
    while *s != 0 {
        s = s.add(1);
        n += 1;
    }
    n
}

/// strerror over a static table; returns NUL-terminated C strings
#[no_mangle]
pub unsafe extern "C" fn strerror(e: i32) -> *const u8 {
    static STR_NOENT: &[u8] = b"No such file or directory\0";
    static STR_BADF: &[u8] = b"Bad file descriptor\0";
    static STR_ECHILD: &[u8] = b"No child processes\0";
    static STR_EAGAIN: &[u8] = b"Resource temporarily unavailable\0";
    static STR_NOMEM: &[u8] = b"Cannot allocate memory\0";
    static STR_EACCES: &[u8] = b"Permission denied\0";
    static STR_FAULT: &[u8] = b"Bad address\0";
    static STR_EXIST: &[u8] = b"File exists\0";
    static STR_INVAL: &[u8] = b"Invalid argument\0";
    static STR_ESPIPE: &[u8] = b"Illegal seek\0";
    static STR_EPIPE: &[u8] = b"Broken pipe\0";
    static STR_PERM: &[u8] = b"Operation not permitted\0";
    static STR_EIO: &[u8] = b"I/O error\0";
    static STR_ESRCH: &[u8] = b"No such process\0";
    static STR_UNKNOWN: &[u8] = b"Unknown error\0";
    match e {
        ENOENT => STR_NOENT.as_ptr(),
        EBADF => STR_BADF.as_ptr(),
        ECHILD => STR_ECHILD.as_ptr(),
        EAGAIN => STR_EAGAIN.as_ptr(),
        ENOMEM => STR_NOMEM.as_ptr(),
        EACCES => STR_EACCES.as_ptr(),
        EFAULT => STR_FAULT.as_ptr(),
        EEXIST => STR_EXIST.as_ptr(),
        EINVAL => STR_INVAL.as_ptr(),
        ESPIPE => STR_ESPIPE.as_ptr(),
        EPIPE => STR_EPIPE.as_ptr(),
        EPERM => STR_PERM.as_ptr(),
        EIO => STR_EIO.as_ptr(),
        ESRCH => STR_ESRCH.as_ptr(),
        _ => STR_UNKNOWN.as_ptr(),
    }
}

unsafe fn cstr(s: *const u8) -> Option<&'static [u8]> {
    if s.is_null() {
        return None;
    }
    let mut len = 0usize;
    while *s.add(len) != 0 && len < 63 {
        len += 1;
    }
    Some(core::slice::from_raw_parts(s, len))
}

// ---------- signals ----------

pub const SIG_DFL: usize = 0;
pub const SIG_ERR: isize = -1;
pub const SIGINT: i32 = 2;
pub const SIGKILL: i32 = 9;
pub const SIGUSR1: i32 = 10;
pub const SIGSEGV: i32 = 11;
pub const SIGUSR2: i32 = 12;
pub const SIGTERM: i32 = 15;

const FABI: u64 = 4096;
const F_SIGACTION: u64 = FABI + 27;
const F_KILL: u64 = FABI + 28;
const F_SIGRETURN: u64 = FABI + 29;

// kernel jumps here after a handler returns: rdi <- uctx pointer, sigreturn
core::arch::global_asm!(
    ".text",
    ".global __cward_sigtramp",
    "__cward_sigtramp:",
    "mov rdi, [rsp]",
    "mov eax, {num}",
    "int 0x80",
    num = const F_SIGRETURN,
);

unsafe extern "C" {
    fn __cward_sigtramp();
}

/// register handler; kernel rewrites the syscall-return context so the
/// handler runs with rdi = signal number, returns the previous handler
#[no_mangle]
pub unsafe extern "C" fn signal(sig: i32, handler: usize) -> isize {
    let r = api::raw6(
        F_SIGACTION,
        sig as u64,
        handler as u64,
        __cward_sigtramp as usize as u64,
        0,
        0,
        0,
    );
    if r >= 0x8000_0000_0000_0000 {
        set_errno(EINVAL);
        SIG_ERR
    } else {
        r as isize
    }
}

#[no_mangle]
pub unsafe extern "C" fn kill(pid: i32, sig: i32) -> i32 {
    c6(F_KILL, pid as u64, sig as u64, 0, 0, 0, 0) as i32
}

#[no_mangle]
pub unsafe extern "C" fn raise(sig: i32) -> i32 {
    kill(getpid(), sig)
}

// the api crate's allocator/panic land here through simplex-api; rustc links
// compiler-builtins (memcpy/memset) into this staticlib for gcc objects
