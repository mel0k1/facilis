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
