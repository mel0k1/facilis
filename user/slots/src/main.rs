#![no_std]
#![no_main]

use simplex_api::{exit, putnum, puts, spawn, taskstat, wait};

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    let (live0, spawned0) = taskstat();
    let mut ok = true;
    for _ in 0..100 {
        let pid = spawn(b"noop");
        if pid == 0 {
            ok = false;
            break;
        }
        if wait(pid) != 0 {
            ok = false;
            break;
        }
    }
    let (live1, spawned1) = taskstat();
    let born = spawned1 - spawned0;
    if ok && born >= 100 && live1 <= live0 + 2 && live1 < 16 {
        puts("slots: ok live=");
        putnum(live1);
        puts(" spawned=");
        putnum(born);
        puts("\n");
        exit(0)
    }
    puts("slots: fail live=");
    putnum(live1);
    puts(" born=");
    putnum(born);
    puts("\n");
    exit(1)
}
