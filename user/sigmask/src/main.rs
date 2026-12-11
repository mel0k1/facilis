#![no_std]
#![no_main]

use core::sync::atomic::{AtomicU64, Ordering};
use vulgaris::{
    exit, fork, getpid, kill, puts, sigaction, sigaltstack, sigaltstack_old, sigprocmask, sleep,
    wait_nohang, SIG_BLOCK, SIG_UNBLOCK, SIGUSR1, SIGUSR2, SS_ONSTACK,
};

static HANDLED: AtomicU64 = AtomicU64::new(0);
static ONALT: AtomicU64 = AtomicU64::new(0);

extern "C" fn on_usr1(_sig: u64) {
    HANDLED.fetch_add(1, Ordering::Relaxed);
}

extern "C" fn on_usr2(_sig: u64) {
    let mut old = [0u8; 24];
    sigaltstack_old(0, 0, &mut old);
    let fl = u32::from_le_bytes([old[8], old[9], old[10], old[11]]);
    if fl & SS_ONSTACK != 0 {
        ONALT.store(1, Ordering::Relaxed);
    }
}

fn fail(stage: &str) -> ! {
    puts("sigmask: fail ");
    puts(stage);
    puts("\n");
    exit(1)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    sigaction(SIGUSR1, on_usr1 as usize);
    let old = sigprocmask(SIG_BLOCK, 1u64 << SIGUSR1);
    if old != 0 {
        fail("old")
    }
    kill(getpid(), SIGUSR1);
    sleep(60);
    if HANDLED.load(Ordering::Relaxed) != 0 {
        fail("blocked")
    }
    puts("sigmask: blocked ok\n");
    sigprocmask(SIG_UNBLOCK, 1u64 << SIGUSR1);
    if HANDLED.load(Ordering::Relaxed) != 1 {
        fail("unblocked")
    }
    puts("sigmask: unblocked ok\n");

    let mut alt = [0u8; 16384];
    sigaltstack(alt.as_mut_ptr() as u64, 16384);
    sigaction(SIGUSR2, on_usr2 as usize);
    kill(getpid(), SIGUSR2);
    sleep(60);
    if ONALT.load(Ordering::Relaxed) == 0 {
        fail("alt")
    }
    puts("sigmask: alt ok\n");

    let c = fork();
    if c == 0 {
        sleep(150);
        exit(7)
    }
    let r0 = wait_nohang(c);
    if r0 != 0 {
        fail("nohang0")
    }
    puts("sigmask: nohang 0\n");
    sleep(300);
    let r1 = wait_nohang(c);
    if r1 != 7 {
        fail("nohang")
    }
    puts("sigmask: nohang ok\n");
    puts("sigmask: ok\n");
    exit(0)
}
