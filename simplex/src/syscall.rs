use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;
use x86_64::VirtAddr;

use crate::frame;
use crate::mem;
use crate::proc;

const SYS_WRITE: u64 = 0;
const SYS_EXIT: u64 = 1;
const SYS_SPAWN: u64 = 2;
const SYS_WAIT: u64 = 3;
const SYS_INFO: u64 = 4;
const SYS_READ: u64 = 5;
const SYS_CLOCK: u64 = 6;
const SYS_SLEEP: u64 = 7;
const SYS_GETPID: u64 = 8;
const SYS_YIELD: u64 = 9;
const SYS_SPAWNIN: u64 = 10;
const SYS_PIPE: u64 = 11;
const SYS_FDINFO: u64 = 12;
const SYS_DUP: u64 = 13;
const SYS_CLOSE: u64 = 14;
const SYS_LIST: u64 = 15;
const SYS_READFILE: u64 = 16;
const SYS_OPEN: u64 = 17;
const SYS_MKDIR: u64 = 18;
const SYS_SPAWNE: u64 = 19;
const SYS_UNLINK: u64 = 20;
const SYS_RMDIR: u64 = 21;
const SYS_RENAME: u64 = 22;
const SYS_CACHESTAT: u64 = 23;
const SYS_SEM_CREATE: u64 = 24;
const SYS_SEM_WAIT: u64 = 25;
const SYS_SEM_POST: u64 = 26;
const SYS_CV_CREATE: u64 = 27;
const SYS_CV_WAIT: u64 = 28;
const SYS_CV_SIGNAL: u64 = 29;
const SYS_CV_BROADCAST: u64 = 30;
const SYS_RMTREE: u64 = 31;

const ERR: u64 = u64::MAX;
const MAX_IO: u64 = 1 << 20;

#[no_mangle]
extern "sysv64" fn syscall_dispatch(num: u64, a1: u64, a2: u64, a3: u64, saved_rsp: u64) -> u64 {
    proc::record_saved(saved_rsp);
    match num {
        SYS_WRITE => sys_write(a1, a2, a3),
        SYS_EXIT => proc::exit_current(a1),
        SYS_SPAWN => sys_spawn(a1, a2),
        SYS_WAIT => sys_wait(a1),
        SYS_INFO => sys_info(a1, a2),
        SYS_READ => sys_read(a1, a2, a3),
        SYS_CLOCK => sys_clock(a1, a2),
        SYS_SLEEP => proc::sleep_for(a1),
        SYS_GETPID => proc::current_id(),
        SYS_YIELD => {
            proc::yield_now();
            0
        }
        SYS_SPAWNIN => {
            let handle = a3 & 0xFFFF_FFFF;
            let mode = a3 >> 32;
            sys_spawnin(a1, a2, handle, mode)
        }
        SYS_PIPE => proc::pipe_create(),
        SYS_FDINFO => proc::fd_info(a1),
        SYS_DUP => proc::fd_dup(a1),
        SYS_CLOSE => proc::fd_close(a1),
        SYS_LIST => sys_list(a1, a2, a3),
        SYS_READFILE => sys_readfile(a1, a2, a3),
        SYS_OPEN => sys_open(a1, a2, a3),
        SYS_MKDIR => sys_mkdir(a1, a2),
        SYS_SPAWNE => sys_spawnex(a1, a2, a3),
        SYS_UNLINK => sys_unlink(a1, a2, false),
        SYS_RMDIR => sys_unlink(a1, a2, true),
        SYS_RENAME => sys_rename(a1, a2),
        SYS_CACHESTAT => sys_cachestat(a1),
        SYS_SEM_CREATE => proc::sem_create(a1),
        SYS_SEM_WAIT => proc::sem_wait(a1),
        SYS_SEM_POST => proc::sem_post(a1),
        SYS_CV_CREATE => proc::cv_create(),
        SYS_CV_WAIT => proc::cv_wait(a1, a2),
        SYS_CV_SIGNAL => proc::cv_signal(a1),
        SYS_CV_BROADCAST => proc::cv_broadcast(a1),
        SYS_RMTREE => sys_rmtree(a1, a2),
        _ => ERR,
    }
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

fn sys_clock(ptr: u64, cap: u64) -> u64 {
    if ptr == 0 || cap == 0 {
        return ERR;
    }
    let (y, mo, d, h, mi, s) = frame::rtc::datetime();
    let mut out = String::new();
    let _ = write!(out, "{:04}-{:02}-{:02} {:02}:{:02}:{:02}\n", y, mo, d, h, mi, s);
    let n = (cap as usize).min(out.len());
    match mem::user_write(VirtAddr::new(ptr), &out.as_bytes()[..n]) {
        Some(k) => k as u64,
        None => ERR,
    }
}

fn sys_spawn(ptr: u64, len: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return 0;
    }
    match mem::user_read(VirtAddr::new(ptr), len as usize) {
        Some(name) => proc::spawn(&name),
        None => 0,
    }
}

fn sys_spawnin(ptr: u64, len: u64, handle: u64, mode: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 || handle == 0 || mode > 1 {
        return 0;
    }
    match mem::user_read(VirtAddr::new(ptr), len as usize) {
        Some(name) => proc::spawn_in(&name, handle, mode),
        None => 0,
    }
}

fn sys_wait(target: u64) -> u64 {
    let current = proc::current_id();
    if current == u64::MAX {
        return ERR;
    }
    match proc::wait(target, current) {
        Ok(code) => code,
        Err(()) => ERR,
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
    let path = match mem::user_read(VirtAddr::new(ptr), len as usize) {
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
    match mem::user_write(VirtAddr::new(buf), &out) {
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
    let path = match mem::user_read(VirtAddr::new(ptr), len as usize) {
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
    match mem::user_write(VirtAddr::new(buf), &data) {
        Some(n) => n as u64,
        None => ERR,
    }
}

fn sys_open(ptr: u64, len: u64, flags: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return ERR;
    }
    match mem::user_read(VirtAddr::new(ptr), len as usize) {
        Some(path) => proc::fd_open(&path, flags),
        None => ERR,
    }
}

fn sys_mkdir(ptr: u64, len: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return ERR;
    }
    match mem::user_read(VirtAddr::new(ptr), len as usize) {
        Some(path) => {
            if crate::fs::mkdir(&path) {
                0
            } else {
                ERR
            }
        }
        None => ERR,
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
    let name = match mem::user_read(VirtAddr::new(ptr), len as usize) {
        Some(n) => n,
        None => return 0,
    };
    let args = match mem::user_read(VirtAddr::new(blob), cap as usize) {
        Some(b) => b,
        None => return 0,
    };
    proc::spawnex(&name, &args)
}

fn sys_unlink(ptr: u64, len: u64, dir: bool) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return ERR;
    }
    let path = match mem::user_read(VirtAddr::new(ptr), len as usize) {
        Some(p) => p,
        None => return ERR,
    };
    if dir {
        if crate::fs::rmdir(&path) {
            0
        } else {
            ERR
        }
    } else {
        // unix semantics: an unlinked file with open fds keeps its data
        // until the last fd closes
        let node = match crate::fs::lookup(&path) {
            Some(n) => n,
            None => return ERR,
        };
        if proc::fd_count_on(node) > 0 {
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
}

fn sys_rmtree(ptr: u64, len: u64) -> u64 {
    if ptr == 0 || len == 0 || len > 64 {
        return ERR;
    }
    let path = match mem::user_read(VirtAddr::new(ptr), len as usize) {
        Some(p) => p,
        None => return ERR,
    };
    if crate::fs::rmtree(&path) {
        0
    } else {
        ERR
    }
}

fn sys_rename(a1: u64, a2: u64) -> u64 {
    let (old, old_len) = unpack_buf(a1);
    let (new, new_len) = unpack_buf(a2);
    if old == 0 || old_len == 0 || old_len > 64 || new == 0 || new_len == 0 || new_len > 64 {
        return ERR;
    }
    let old_p = match mem::user_read(VirtAddr::new(old), old_len as usize) {
        Some(p) => p,
        None => return ERR,
    };
    let new_p = match mem::user_read(VirtAddr::new(new), new_len as usize) {
        Some(p) => p,
        None => return ERR,
    };
    if crate::fs::rename(&old_p, &new_p) {
        0
    } else {
        ERR
    }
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
    match mem::user_write(VirtAddr::new(ptr), &buf) {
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
        "os       facilis 0.4.0\nkernel   simplex 0.4.0\nuptime   {} ms\n",
        frame::legacy::uptime_ms()
    );
    let n = (cap as usize).min(s.len());
    match mem::user_write(VirtAddr::new(ptr), &s.as_bytes()[..n]) {
        Some(k) => k as u64,
        None => ERR,
    }
}
