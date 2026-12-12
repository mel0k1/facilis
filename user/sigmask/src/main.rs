#![no_std]
#![no_main]

use core::sync::atomic::{AtomicU64, Ordering};
use vulgaris::{
    exit, fork, getpgid, getpid, kill, puts, setpgid, sigaction, sigaction_f, sigaltstack,
    sigaltstack_old, sigprocmask, sleep, wait_nohang, SA_RESTART, SIG_BLOCK, SIGCHLD, SIG_UNBLOCK,
    SIGUSR1, SIGUSR2, SS_ONSTACK,
};

static HANDLED: AtomicU64 = AtomicU64::new(0);
static ONALT: AtomicU64 = AtomicU64::new(0);
static CHLD: AtomicU64 = AtomicU64::new(0);

extern "C" fn on_chld(_sig: u64) {
    CHLD.fetch_add(1, Ordering::Relaxed);
}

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

    setpgid(0, 0);
    let pg = getpgid(0);
    let c3 = fork();
    if c3 == 0 {
        sleep(300);
        exit(9)
    }
    sleep(50);
    kill((-(pg as i64)) as u64, SIGUSR1);
    sleep(60);
    if HANDLED.load(Ordering::Relaxed) != 2 {
        fail("killpg")
    }
    let r3 = wait_nohang(c3);
    if r3 != 9 {
        fail("killpg2")
    }
    puts("sigmask: killpg ok\n");

    sigaction_f(SIGCHLD, on_chld as usize, SA_RESTART);
    let c4 = fork();
    if c4 == 0 {
        sleep(60);
        exit(5)
    }
    sleep(100);
    if CHLD.load(Ordering::Relaxed) != 1 {
        fail("chld")
    }
    let r4 = wait_nohang(c4);
    if r4 != 5 {
        fail("chld2")
    }
    puts("sigmask: chld ok\n");
    puts("sigmask: ok\n");
    exit(0)
}
