use alloc::string::String;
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
        _ => ERR,
    }
}

fn sys_write(fd: u64, ptr: u64, len: u64) -> u64 {
    if ptr == 0 || len == 0 || len > MAX_IO {
        return ERR;
    }
    if fd != 1 {
        return ERR;
    }
    if let Some(h) = proc::out_pipe() {
        return proc::pipe_write(h, ptr, len);
    }
    match mem::user_read(VirtAddr::new(ptr), len as usize) {
        Some(data) => {
            frame::serial::write_bytes(&data);
            data.len() as u64
        }
        None => ERR,
    }
}

fn sys_read(fd: u64, ptr: u64, cap: u64) -> u64 {
    if fd != 0 || ptr == 0 || cap == 0 || cap > MAX_IO {
        return ERR;
    }
    if let Some(h) = proc::in_pipe() {
        return proc::pipe_read(h, ptr, cap);
    }
    match frame::keyboard::take(cap as usize) {
        Some(data) => mem::user_write(VirtAddr::new(ptr), &data)
            .map(|n| n as u64)
            .unwrap_or(ERR),
        None => proc::block_for_key(ptr, cap),
    }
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

fn sys_info(ptr: u64, cap: u64) -> u64 {
    if ptr == 0 || cap == 0 {
        return ERR;
    }
    let mut s = String::new();
    let _ = write!(
        s,
        "os       facilis 0.3.0\nkernel   simplex 0.3.0\nuptime   {} ms\n",
        frame::legacy::uptime_ms()
    );
    let n = (cap as usize).min(s.len());
    match mem::user_write(VirtAddr::new(ptr), &s.as_bytes()[..n]) {
        Some(k) => k as u64,
        None => ERR,
    }
}
