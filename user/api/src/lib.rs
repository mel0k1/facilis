#![no_std]

use core::arch::asm;
use core::panic::PanicInfo;

pub const SYS_WRITE: u64 = 0;
pub const SYS_EXIT: u64 = 1;
pub const SYS_SPAWN: u64 = 2;
pub const SYS_WAIT: u64 = 3;
pub const SYS_INFO: u64 = 4;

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

pub fn spawn(name: &[u8]) -> u64 {
    sys3(SYS_SPAWN, name.as_ptr() as u64, name.len() as u64, 0)
}

pub fn wait(pid: u64) -> u64 {
    sys3(SYS_WAIT, pid, 0, 0)
}

pub fn info(buf: &mut [u8]) -> u64 {
    sys3(SYS_INFO, buf.as_mut_ptr() as u64, buf.len() as u64, 0)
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
