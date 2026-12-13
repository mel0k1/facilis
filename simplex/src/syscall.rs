use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use crate::frame::mem;
use crate::proc;

const FABI: u64 = 4096;

const SYS_READ: u64 = 0;
const SYS_WRITE: u64 = 1;
const SYS_OPEN: u64 = 2;
const SYS_CLOSE: u64 = 3;
const SYS_LSEEK: u64 = 8;
const SYS_PREAD: u64 = 17;
const SYS_PWRITE: u64 = 18;
const SYS_PIPE: u64 = 22;
const SYS_DUP: u64 = 32;
const SYS_NANOSLEEP: u64 = 35;
const SYS_GETPID: u64 = 39;
const SYS_EXIT: u64 = 60;
const SYS_RENAME: u64 = 82;
const SYS_MKDIR: u64 = 83;
const SYS_RMDIR: u64 = 84;
const SYS_LINK: u64 = 86;
const SYS_UNLINK: u64 = 87;
const SYS_BRK: u64 = 12;
const SYS_MMAP: u64 = 9;
const SYS_MPROTECT: u64 = 10;
const SYS_MUNMAP: u64 = 11;
const SYS_READV: u64 = 19;
const SYS_WRITEV: u64 = 20;
const SYS_SCHED_YIELD: u64 = 24;
const SYS_GETTID: u64 = 186;
const SYS_CLOCK_GETTIME: u64 = 228;
const SYS_EXIT_GROUP: u64 = 231;
const SYS_OPENAT: u64 = 257;
const SYS_GETPPID: u64 = 110;
const SYS_MKNOD: u64 = 133;
const SYS_SIGPROCMASK: u64 = 14;
const SYS_SIGALTSTACK: u64 = 131;
const SYS_FSYNC: u64 = 74;
const AT_FDCWD: u64 = (-100i64) as u64;

const F_SPAWN: u64 = FABI;
const F_SPAWNE: u64 = FABI + 1;
const F_SPAWNIN: u64 = FABI + 2;
const F_WAIT: u64 = FABI + 3;
const F_INFO: u64 = FABI + 4;
const F_CLOCK: u64 = FABI + 5;
const F_SLEEP: u64 = FABI + 6;
const F_YIELD: u64 = FABI + 7;
const F_FDINFO: u64 = FABI + 8;
const F_LIST: u64 = FABI + 9;
const F_READFILE: u64 = FABI + 10;
const F_CACHESTAT: u64 = FABI + 11;
const F_SEM_CREATE: u64 = FABI + 12;
const F_SEM_WAIT: u64 = FABI + 13;
const F_SEM_POST: u64 = FABI + 14;
const F_CV_CREATE: u64 = FABI + 15;
const F_CV_WAIT: u64 = FABI + 16;
const F_CV_SIGNAL: u64 = FABI + 17;
const F_CV_BROADCAST: u64 = FABI + 18;
const F_RMTREE: u64 = FABI + 19;
const F_MUTEX_CREATE: u64 = FABI + 20;
const F_MUTEX_LOCK: u64 = FABI + 21;
const F_MUTEX_UNLOCK: u64 = FABI + 22;
const F_MUTEX_TRYLOCK: u64 = FABI + 23;
const F_TASKSTAT: u64 = FABI + 24;
const F_SPAWNADV: u64 = FABI + 25;
const F_FRAMESTAT: u64 = FABI + 26;
const F_SIGACTION: u64 = FABI + 27;
const F_KILL: u64 = FABI + 28;
const F_SIGRETURN: u64 = FABI + 29;
const F_FORK: u64 = FABI + 30;
const F_MOUNT: u64 = FABI + 31;
const F_SETPGID: u64 = FABI + 32;
const F_GETPGID: u64 = FABI + 33;
const F_SETSID: u64 = FABI + 34;
const F_TCSETPGRP: u64 = FABI + 35;
const F_TCGETPGRP: u64 = FABI + 36;
const F_SIGQUEUE: u64 = FABI + 37;
const F_UMOUNT: u64 = FABI + 38;
const F_POLL: u64 = FABI + 39;
const F_MSYNC: u64 = FABI + 40;
const F_CV_WAITERS: u64 = FABI + 41;
const F_RAMMOUNT: u64 = FABI + 42;

const SYS_SOCKET: u64 = 41;
const SYS_CONNECT: u64 = 42;
const SYS_SENDTO: u64 = 43;
const SYS_RECVFROM: u64 = 44;

const ERR: u64 = u64::MAX;
const MAX_IO: u64 = 1 << 20;
const MAX_PATH: usize = 64;

pub const VERSION: &str = "0.33.14";
pub const LINUX_SYSCALLS: u64 = 33;
pub const FACILIS_SYSCALLS: u64 = 42;

struct NoPreempt;

impl NoPreempt {
    fn new() -> Self {
        proc::set_no_preempt(true);
        NoPreempt
    }
}

impl Drop for NoPreempt {
    fn drop(&mut self) {
        proc::set_no_preempt(false);
    }
}

pub extern "sysv64" fn syscall_dispatch(
    num: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    a4: u64,
    a5: u64,
    a6: u64,
    saved_rsp: u64,
) -> u64 {
    proc::record_saved(saved_rsp);
    let _guard = NoPreempt::new();
    let r = match num {
        SYS_READ => sys_read(a1, a2, a3),
        SYS_WRITE => sys_write(a1, a2, a3),
        SYS_OPEN => sys_open(a1, a2),
        SYS_CLOSE => proc::fd_close(a1),
        SYS_LSEEK => proc::fd_seek(a1, a2, a3),
        SYS_PREAD => sys_pread(a1, a2, a3, a4),
        SYS_PWRITE => sys_pwrite(a1, a2, a3, a4),
        SYS_PIPE => sys_pipe(a1),
        SYS_DUP => proc::fd_dup(a1),
        SYS_NANOSLEEP => sys_nanosleep(a1),
        SYS_GETPID => proc::current_id(),
        SYS_EXIT => proc::exit_current(a1),
        SYS_RENAME => sys_rename(a1, a2),
        SYS_SOCKET => sys_socket(a1, a2),
        SYS_CONNECT => sys_connect(a1, a2, a3),
        SYS_SENDTO => sys_sendto(a1, a2, a3, a4, a5),
        SYS_RECVFROM => sys_recvfrom(a1, a2, a3, a4, a5),
        SYS_MKDIR => sys_mkdir(a1),
        SYS_RMDIR => sys_rmdir(a1),
        SYS_LINK => sys_link(a1, a2),
        SYS_UNLINK => sys_unlink(a1),
        SYS_BRK => proc::sys_brk(a1),
        SYS_MMAP => proc::sys_mmap(a1, a2, a3, a4, a5, a6),
        SYS_MPROTECT => proc::sys_mprotect(a1, a2, a3),
        SYS_MUNMAP => proc::sys_munmap(a1, a2),
        SYS_READV => sys_readv(a1, a2, a3),
        SYS_WRITEV => sys_writev(a1, a2, a3),
        SYS_SCHED_YIELD => {
            proc::yield_now();
            0
        }
        SYS_GETTID => proc::current_id(),
        SYS_CLOCK_GETTIME => sys_clock_gettime(a1, a2),
        SYS_EXIT_GROUP => proc::exit_current(a1),
        SYS_OPENAT => sys_openat(a1, a2, a3, a4),
        SYS_GETPPID => proc::sys_getppid(),
        SYS_MKNOD => sys_mknod(a1, a2),
        SYS_SIGPROCMASK => proc::sig_procmask(a1, a2, a3),
        SYS_SIGALTSTACK => proc::sig_altstack(a1, a2),
        SYS_FSYNC => proc::fsync_fd(a1),
        F_SPAWN => sys_spawn(a1, a2),
        F_SPAWNE => sys_spawnex(a1, a2, a3),
        F_SPAWNIN => {
            let handle = a3 & 0xFFFF_FFFF;
            let mode = a3 >> 32;
            sys_spawnin(a1, a2, handle, mode)
        }
        F_WAIT => sys_wait(a1, a2),
        F_INFO => sys_info(a1, a2),
        F_CLOCK => sys_clock(a1, a2),
        F_SLEEP => {
            if proc::has_pending_blocker() {
                ERR
            } else {
                proc::sleep_for(a1)
            }
        }
        F_YIELD => {
            proc::yield_now();
            0
        }
        F_FDINFO => proc::fd_info(a1),
        F_LIST => sys_list(a1, a2, a3),
        F_READFILE => sys_readfile(a1, a2, a3),
        F_CACHESTAT => sys_cachestat(a1),
        F_SEM_CREATE => proc::sem_create(a1),
        F_SEM_WAIT => proc::sem_wait(a1),
        F_SEM_POST => proc::sem_post(a1),
        F_CV_CREATE => proc::cv_create(),
        F_CV_WAIT => proc::cv_wait(a1, a2),
        F_CV_SIGNAL => proc::cv_signal(a1),
        F_CV_BROADCAST => proc::cv_broadcast(a1),
        F_RMTREE => sys_rmtree(a1, a2),
        F_MUTEX_CREATE => proc::mutex_create(),
        F_MUTEX_LOCK => proc::mutex_lock(a1),
        F_MUTEX_UNLOCK => proc::mutex_unlock(a1),
        F_MUTEX_TRYLOCK => proc::mutex_trylock(a1),
        F_TASKSTAT => proc::taskstat(),
        F_SPAWNADV => sys_spawnadv(a1, a2, a3, a4),
        F_FRAMESTAT => {
            let (total, free) = mem::frame_stats();
            (total << 32) | (free & 0xFFFF_FFFF)
        }
        F_SIGACTION => proc::sig_set_handler(a1, a2, a3, a4),
        F_KILL => proc::sig_send(a1, a2),
        F_SIGRETURN => proc::sig_return(a1),
        F_FORK => proc::fork_current(),
        F_MOUNT => sys_mount(a1, a2, a3),
        F_SETPGID => proc::sys_setpgid(a1, a2),
        F_GETPGID => proc::sys_getpgid(a1),
        F_SETSID => proc::sys_setsid(),
        F_TCSETPGRP => proc::sys_tcsetpgrp(a1),
        F_TCGETPGRP => proc::sys_tcgetpgrp(),
        F_SIGQUEUE => proc::sig_queue(a1, a2, a3),
        F_UMOUNT => proc::sys_umount(a1, a2),
        F_POLL => proc::sys_poll(a1, a2, a3),
        F_MSYNC => proc::sys_msync(a1, a2, a3),
        F_CV_WAITERS => proc::cv_waiters(a1),
        F_RAMMOUNT => sys_rammount(a1, a2),
        _ => ERR,
    };
    proc::signal_tail(saved_rsp, r)
}

fn user_path(ptr: u64) -> Option<Vec<u8>> {
    if ptr == 0 {
        return None;
    }
    let mut out = Vec::new();
    for _ in 0..MAX_PATH {
        let byte = proc::uread_fill(ptr.wrapping_add(out.len() as u64), 1)?;
        if byte[0] == 0 {
            return Some(out);
        }
        out.push(byte[0]);
    }
    None
}

fn sys_write(fd: u64, ptr: u64, len: u64) -> u64 {
    if ptr == 0 || len == 0 || len > MAX_IO {
        return ERR;
    }
    proc::write_fd(fd, ptr, len)
}

fn sys_read(fd: u64, ptr: u64, cap: u64) -> u64 {
    if ptr == 0 || cap == 0 || cap > MAX_IO {
        return ERR;
    }
    proc::read_fd(fd, ptr, cap)
}

fn sys_pread(fd: u64, ptr: u64, cap: u64, offset: u64) -> u64 {
    if ptr == 0 || cap == 0 || cap > MAX_IO {
        return ERR;
    }
    proc::pread_fd(fd, ptr, cap, offset)
}

fn sys_pwrite(fd: u64, ptr: u64, len: u64, offset: u64) -> u64 {
    if ptr == 0 || len == 0 || len > MAX_IO {
        return ERR;
    }
    proc::pwrite_fd(fd, ptr, len, offset)
}

fn sys_pipe(buf: u64) -> u64 {
    if buf == 0 {
        return ERR;
    }
    let (rd, wr) = match proc::pipe_pair() {
        Some(v) => v,
        None => return ERR,
    };
    let mut out = [0u8; 16];
    out[0..8].copy_from_slice(&rd.to_le_bytes());
    out[8..16].copy_from_slice(&wr.to_le_bytes());
    match proc::uwrite_fill(buf, &out) {
        Some(_) => 0,
        None => ERR,
    }
}

fn sys_nanosleep(ts: u64) -> u64 {
    if ts == 0 {
        return ERR;
    }
    if proc::has_pending_blocker() {
        return ERR;
    }
    let raw = match proc::uread_fill(ts, 16) {
        Some(b) => b,
        None => return ERR,
    };
    let sec = u64::from_le_bytes(raw[0..8].try_into().unwrap_or([0; 8]));
    let nsec = u64::from_le_bytes(raw[8..16].try_into().unwrap_or([0; 8]));
    let ms = sec.saturating_mul(1000) + nsec / 1_000_000;
    proc::sleep_for(ms)
}

fn sys_clock(ptr: u64, cap: u64) -> u64 {
    if ptr == 0 || cap == 0 {
        return ERR;
    }
    let (y, mo, d, h, mi, s) = crate::dev::rtc::datetime();
    let mut out = String::new();
    let _ = write!(out, "{:04}-{:02}-{:02} {:02}:{:02}:{:02}\n", y, mo, d, h, mi, s);
    let n = (cap as usize).min(out.len());
    match proc::uwrite_fill(ptr, &out.as_bytes()[..n]) {
        Some(k) => k as u64,
        None => ERR,
    }
}

fn sys_spawn(ptr: u64, len: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return 0;
    }
    match proc::uread_fill(ptr, len as usize) {
        Some(name) => proc::spawn(&name),
        None => 0,
    }
}

fn sys_spawnin(ptr: u64, len: u64, handle: u64, mode: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 || handle == 0 || mode > 1 {
        return 0;
    }
    match proc::uread_fill(ptr, len as usize) {
        Some(name) => proc::spawn_in(&name, handle, mode),
        None => 0,
    }
}

fn sys_wait(target: u64, opts: u64) -> u64 {
    let current = proc::current_id();
    if current == u64::MAX {
        return ERR;
    }
    match proc::wait(target, current, opts & 1 != 0) {
        Ok(code) => code,
        Err(code) => code,
    }
}

fn unpack_buf(a3: u64) -> (u64, u64) {
    (a3 & 0xFFFF_FFFF_FFFF, a3 >> 48)
}

fn sys_list(ptr: u64, len: u64, a3: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return ERR;
    }
    let (buf, cap) = unpack_buf(a3);
    if buf == 0 || cap == 0 || cap > 65536 {
        return ERR;
    }
    let path = match proc::uread_fill(ptr, len as usize) {
        Some(p) => p,
        None => return ERR,
    };
    let entries = match crate::fs::list(&path) {
        Some(e) => e,
        None => return ERR,
    };
    let mut out = Vec::new();
    for (kind, name) in &entries {
        out.push(*kind);
        let end = name.iter().position(|&b| b == 0).unwrap_or(16);
        out.extend_from_slice(&name[..end]);
        out.push(0);
    }
    if out.len() as u64 > cap {
        return ERR;
    }
    match proc::uwrite_fill(buf, &out) {
        Some(_) => entries.len() as u64,
        None => ERR,
    }
}

fn sys_readfile(ptr: u64, len: u64, a3: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return ERR;
    }
    let (buf, cap) = unpack_buf(a3);
    if buf == 0 || cap == 0 || cap > MAX_IO {
        return ERR;
    }
    let path = match proc::uread_fill(ptr, len as usize) {
        Some(p) => p,
        None => return ERR,
    };
    let data = match crate::fs::readfile(&path) {
        Some(d) => d,
        None => return ERR,
    };
    if data.len() as u64 > cap {
        return ERR;
    }
    match proc::uwrite_fill(buf, &data) {
        Some(n) => n as u64,
        None => ERR,
    }
}

fn sys_openat(dirfd: u64, path_ptr: u64, flags: u64, _mode: u64) -> u64 {

    if dirfd != AT_FDCWD {
        return proc::err(proc::EBADF);
    }
    let path = match user_path(path_ptr) {
        Some(p) => p,
        None => return proc::err(proc::EFAULT),
    };
    proc::fd_open(&path, flags)
}

fn read_iovec(iov: u64, i: u64) -> Option<(u64, u64)> {
    let raw = proc::uread_fill(iov.wrapping_add(i * 16), 16)?;
    let base = u64::from_le_bytes(raw[0..8].try_into().ok()?);
    let len = u64::from_le_bytes(raw[8..16].try_into().ok()?);
    if len > MAX_IO {
        return None;
    }
    Some((base, len))
}

fn sys_writev(fd: u64, iov: u64, iovcnt: u64) -> u64 {
    if iovcnt == 0 || iovcnt > 1024 {
        return proc::err(proc::EINVAL);
    }
    let mut total = 0u64;
    for i in 0..iovcnt {
        let (base, len) = match read_iovec(iov, i) {
            Some(v) => v,
            None => {
                if total == 0 {
                    return proc::err(proc::EFAULT);
                }
                return total;
            }
        };
        if len == 0 {
            continue;
        }
        let r = proc::write_fd(fd, base, len);
        if (r as i64) < 0 {
            if total == 0 {
                return r;
            }
            return total;
        }
        total += r;
        if r < len {
            break;
        }
    }
    total
}

fn sys_readv(fd: u64, iov: u64, iovcnt: u64) -> u64 {
    if iovcnt == 0 || iovcnt > 1024 {
        return proc::err(proc::EINVAL);
    }
    let mut total = 0u64;
    for i in 0..iovcnt {
        let (base, len) = match read_iovec(iov, i) {
            Some(v) => v,
            None => {
                if total == 0 {
                    return proc::err(proc::EFAULT);
                }
                return total;
            }
        };
        if len == 0 {
            continue;
        }
        let r = proc::read_fd(fd, base, len);
        if (r as i64) < 0 {
            if total == 0 {
                return r;
            }
            return total;
        }
        total += r;
        if r < len {
            break;
        }
    }
    total
}

fn sys_clock_gettime(clk: u64, tp: u64) -> u64 {
    if clk > 1 {
        return proc::err(proc::EINVAL);
    }
    let ms = crate::dev::legacy::uptime_ms();
    let buf = [
        (ms / 1000).to_le_bytes(),
        ((ms % 1000) * 1_000_000).to_le_bytes(),
    ]
    .concat();
    match proc::uwrite_fill(tp, &buf) {
        Some(_) => 0,
        None => proc::err(proc::EFAULT),
    }
}

fn sys_open(path_ptr: u64, flags: u64) -> u64 {
    let path = match user_path(path_ptr) {
        Some(p) => p,
        None => return ERR,
    };
    proc::fd_open(&path, flags)
}

fn sys_mknod(path_ptr: u64, mode: u64) -> u64 {
    if path_ptr == 0 {
        return ERR;
    }
    let path = match user_path(path_ptr) {
        Some(p) => p,
        None => return ERR,
    };
    if mode & 0xF000 != 0x1000 {
        return ERR;
    }
    if crate::fs::lookup(&path).is_some() {
        return ERR;
    }
    let h = proc::pipe_create();
    if !crate::fs::mkfifo(&path, h) {
        return ERR;
    }
    0
}

fn sys_mkdir(path_ptr: u64) -> u64 {
    let path = match user_path(path_ptr) {
        Some(p) => p,
        None => return ERR,
    };
    if crate::fs::mkdir(&path) {
        0
    } else {
        ERR
    }
}

fn sys_rmdir(path_ptr: u64) -> u64 {
    let path = match user_path(path_ptr) {
        Some(p) => p,
        None => return ERR,
    };
    if crate::fs::rmdir(&path) {
        0
    } else {
        ERR
    }
}

fn sys_spawnex(ptr: u64, len: u64, a3: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return 0;
    }
    let (blob, cap) = unpack_buf(a3);
    if blob == 0 || cap > 1024 {
        return 0;
    }
    let name = match proc::uread_fill(ptr, len as usize) {
        Some(n) => n,
        None => return 0,
    };
    let args = match proc::uread_fill(blob, cap as usize) {
        Some(b) => b,
        None => return 0,
    };
    proc::spawnex(&name, &args)
}

fn sys_mount(dev: u64, ptr: u64, len: u64) -> u64 {
    if dev >= 3 || ptr == 0 || len == 0 || len > 64 {
        return ERR;
    }
    let path = match proc::uread_fill(ptr, len as usize) {
        Some(p) => p,
        None => return ERR,
    };
    if crate::fs::mount_dev(dev as usize, &path) {
        0
    } else {
        ERR
    }
}

fn sys_rammount(ptr: u64, len: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return ERR;
    }
    let path = match proc::uread_fill(ptr, len as usize) {
        Some(p) => p,
        None => return ERR,
    };
    if crate::fs::mount_ram(&path) {
        0
    } else {
        ERR
    }
}

// network sockets: kind 1 = TCP, 2 = UDP (a2 = udp bind port, 0 =
// ephemeral); success returns a socket fd
fn sys_socket(kind: u64, port: u64) -> u64 {
    crate::log!("net: sys_socket kind={} port={}", kind, port);
    let id = crate::net::socket_open(kind, port as u16);
    if id < 0 {
        return ERR;
    }
    proc::socket_fd(id as u64)
}

fn sys_connect(fd: u64, ip: u64, port: u64) -> u64 {
    crate::log!(
        "net: sys_connect fd={} ip={:#x} port={} pid={}",
        fd,
        ip,
        port,
        proc::current_id()
    );
    let id = match proc::fd_socket(fd) {
        Some(i) => i,
        None => return ERR,
    };
    if ip > 0xFFFF_FFFF || port == 0 || port > 0xFFFF {
        return ERR;
    }
    match crate::net::sock_connect(id, ip as u32, port as u16) {
        0 => 0,
        _ => ERR,
    }
}

fn sys_sendto(fd: u64, ptr: u64, len: u64, ip: u64, port: u64) -> u64 {
    crate::log!("net: sys_sendto fd={} len={} ip={:#x} port={}", fd, len, ip, port);
    if ptr == 0 || len == 0 || len > MAX_IO {
        return ERR;
    }
    let data = match proc::uread_fill(ptr, len as usize) {
        Some(d) => d,
        None => return ERR,
    };
    let id = match proc::fd_socket(fd) {
        Some(i) => i,
        None => return ERR,
    };
    if ip > 0xFFFF_FFFF || port == 0 || port > 0xFFFF {
        return ERR;
    }
    match crate::net::sock_send(id, &data, ip as u32, port as u16) {
        n if n >= 0 => n as u64,
        _ => ERR,
    }
}

fn sys_recvfrom(fd: u64, ptr: u64, len: u64, ip_out: u64, port_out: u64) -> u64 {
    crate::log!("net: sys_recvfrom fd={} len={}", fd, len);
    if ptr == 0 || len == 0 || len > MAX_IO {
        return ERR;
    }
    let id = match proc::fd_socket(fd) {
        Some(i) => i,
        None => return ERR,
    };
    let mut buf = alloc::vec![0u8; len as usize];
    let mut src_ip = 0u32;
    let mut src_port = 0u16;
    match crate::net::sock_recv(id, &mut buf, Some((&mut src_ip, &mut src_port))) {
        0 => 0,
        n if n > 0 => {
            let k = proc::uwrite_fill(ptr, &buf[..n as usize]);
            if ip_out != 0 {
                let _ = proc::uwrite_fill(ip_out, &src_ip.to_be_bytes());
            }
            if port_out != 0 {
                let _ = proc::uwrite_fill(port_out, &src_port.to_be_bytes());
            }
            match k {
                Some(v) => v as u64,
                None => ERR,
            }
        }
        _ => ERR,
    }
}

fn sys_unlink(path_ptr: u64) -> u64 {
    let path = match user_path(path_ptr) {
        Some(p) => p,
        None => return ERR,
    };
    let node = match crate::fs::lookup(&path) {
        Some(n) => n,
        None => return ERR,
    };
    let kind = crate::fs::node_kind(node);
    if kind == crate::fs::KIND_FIFO {
        return if crate::fs::unlink_fifo(node) {
            0
        } else {
            ERR
        };
    }
    if kind != crate::fs::KIND_FILE {
        return ERR;
    }
    let start = match crate::fs::node_start(node) {
        Some(s) => s,
        None => return ERR,
    };
    let dev = crate::fs::node_dev(node).unwrap_or(0);
    if proc::fd_count_on_data(dev, start) > 0 {
        if crate::fs::unlink_soft(node) {
            0
        } else {
            ERR
        }
    } else if crate::fs::unlink(&path) {
        0
    } else {
        ERR
    }
}

fn sys_rmtree(ptr: u64, len: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return ERR;
    }
    let path = match proc::uread_fill(ptr, len as usize) {
        Some(p) => p,
        None => return ERR,
    };
    if crate::fs::rmtree(&path) {
        0
    } else {
        ERR
    }
}

fn sys_rename(old_ptr: u64, new_ptr: u64) -> u64 {
    let old = match user_path(old_ptr) {
        Some(p) => p,
        None => return ERR,
    };
    let new = match user_path(new_ptr) {
        Some(p) => p,
        None => return ERR,
    };
    if crate::fs::rename(&old, &new) {
        0
    } else {
        ERR
    }
}

fn sys_link(old_ptr: u64, new_ptr: u64) -> u64 {
    let old = match user_path(old_ptr) {
        Some(p) => p,
        None => return ERR,
    };
    let new = match user_path(new_ptr) {
        Some(p) => p,
        None => return ERR,
    };
    if crate::fs::link(&old, &new) {
        0
    } else {
        ERR
    }
}

fn sys_spawnadv(ptr: u64, len: u64, a3: u64, a4: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return 0;
    }
    let (blob, cap) = unpack_buf(a3);
    if blob == 0 || cap > 1024 {
        return 0;
    }
    let name = match proc::uread_fill(ptr, len as usize) {
        Some(n) => n,
        None => return 0,
    };
    let args = match proc::uread_fill(blob, cap as usize) {
        Some(b) => b,
        None => return 0,
    };
    let handle = a4 & 0xFFFF_FFFF;
    let mode = a4 >> 32;
    proc::spawn_adv(&name, &args, handle, mode)
}

fn sys_cachestat(ptr: u64) -> u64 {
    if ptr == 0 {
        return ERR;
    }
    let (h, m, f) = crate::fs::cache_stats();
    let mut buf = [0u8; 24];
    buf[0..8].copy_from_slice(&h.to_le_bytes());
    buf[8..16].copy_from_slice(&m.to_le_bytes());
    buf[16..24].copy_from_slice(&f.to_le_bytes());
    match proc::uwrite_fill(ptr, &buf) {
        Some(_) => 0,
        None => ERR,
    }
}

fn sys_info(ptr: u64, cap: u64) -> u64 {
    if ptr == 0 || cap == 0 {
        return ERR;
    }
    let mut s = String::new();
    let _ = write!(
        s,
        "os       facilis {}\nkernel   simplex {}\narch     x86_64\nuptime   {} ms\n",
        VERSION,
        VERSION,
        crate::dev::legacy::uptime_ms()
    );
    let n = (cap as usize).min(s.len());
    match proc::uwrite_fill(ptr, &s.as_bytes()[..n]) {
        Some(k) => k as u64,
        None => ERR,
    }
}
