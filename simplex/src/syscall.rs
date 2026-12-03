use alloc::string::String;
use core::fmt::Write;
use x86_64::VirtAddr;

use crate::frame::legacy;
use crate::frame::serial;
use crate::mem;
use crate::proc;

const SYS_WRITE: u64 = 0;
const SYS_EXIT: u64 = 1;
const SYS_SPAWN: u64 = 2;
const SYS_WAIT: u64 = 3;
const SYS_INFO: u64 = 4;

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
        _ => ERR,
    }
}

fn sys_write(_fd: u64, ptr: u64, len: u64) -> u64 {
    if ptr == 0 || len == 0 || len > MAX_IO {
        return ERR;
    }
    match mem::user_read(VirtAddr::new(ptr), len as usize) {
        Some(data) => {
            serial::write_bytes(&data);
            data.len() as u64
        }
        None => {
            let (p4, _) = x86_64::registers::control::Cr3::read();
            crate::log!(
                "write fail ptr {:#x} cr3 {:#x}",
                ptr,
                p4.start_address().as_u64()
            );
            mem::tables_dump(VirtAddr::new(ptr));
            ERR
        }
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
        "os       facilis 0.1.0\nkernel   simplex 0.1.0\nuptime   {} ms\n",
        legacy::uptime_ms()
    );
    let n = (cap as usize).min(s.len());
    match mem::user_write(VirtAddr::new(ptr), &s.as_bytes()[..n]) {
        Some(k) => k as u64,
        None => ERR,
    }
}
