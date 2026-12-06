#![no_std]
#![no_main]

use vulgaris::{exit, getpid, putnum, puts, sigaction, sigqueue, sleep};
use core::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

unsafe extern "sysv64" fn on_rt(sig: u64, val: u64) {
    puts("rt: sig ");
    putnum(sig);
    puts(" val ");
    putnum(val);
    puts("\n");
    N.fetch_add(1, Ordering::Relaxed);
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe { sigaction(34, on_rt as usize) };
    let me = getpid();
    sigqueue(me, 34, 111);
    sigqueue(me, 34, 222);
    sleep(100);
    let n = N.load(Ordering::Relaxed);
    puts("rt: count ");
    putnum(n as u64);
    puts("\n");
    if n == 2 {
        puts("rt: ok\n");
        exit(0)
    }
    puts("rt: fail\n");
    exit(1)
}
