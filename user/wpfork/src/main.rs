#![no_std]
#![no_main]

use vulgaris::{exit, fork, pipe2, puts, read_fd, sleep, wait, write_res};

static mut BUF: [u8; 16] = [0; 16];
static mut CANARY: u64 = 0;

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let (rd, wr) = pipe2();
    let child = fork();
    if child == 0 {
        let buf = unsafe { &mut *core::ptr::addr_of_mut!(BUF) };
        let n = read_fd(rd, buf);
        if n == u64::MAX {
            puts("wpfork: child read fail\n");
            exit(2)
        }
        let s = core::str::from_utf8(&buf[..n as usize]).unwrap_or("?");
        puts("wpfork: child got [");
        puts(s);
        puts("]\n");
        exit(0)
    }
    sleep(100);
    write_res(wr, b"wp ok");
    sleep(100);
    let canary = unsafe { core::ptr::addr_of!(CANARY).read() };
    if canary != 0 {
        puts("wpfork: parent dirty\n");
        exit(1)
    }
    puts("wpfork: parent clean\n");
    let _ = wait(child);
    puts("wpfork: ok\n");
    exit(0)
}
