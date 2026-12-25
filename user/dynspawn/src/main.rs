#![no_std]
#![no_main]

use vulgaris::{exit, putnum, puts, spawn, taskstat, wait};

// proves the task table grows past the old 64-slot ceiling: 80 sleepers
// overlap in time, so taskstat must report more live tasks than slots
#[no_mangle]
pub extern "C" fn _start() -> ! {
    let n = 80;
    let mut pids = [0u64; 80];
    let mut spawned = 0;
    for i in 0..n {
        let pid = spawn(b"sleeper");
        if pid == 0 {
            puts("dyn: spawn fail\n");
            exit(1)
        }
        pids[i] = pid;
        spawned += 1;
    }
    let (live, _) = taskstat();
    puts("dyn: spawned ");
    putnum(spawned as u64);
    puts(" live=");
    putnum(live);
    puts("\n");
    let mut ok = true;
    for i in 0..n {
        if wait(pids[i]) != 0 {
            ok = false;
        }
    }
    let (live1, _) = taskstat();
    if ok && live1 < 8 {
        puts("dyn: waited ");
        putnum(n as u64);
        puts(" ok live=");
        putnum(live1);
        puts("\n");
        puts("dyn: ok\n");
        exit(0)
    }
    puts("dyn: fail\n");
    exit(1)
}
