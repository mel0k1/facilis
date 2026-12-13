#![no_std]
#![no_main]

use vulgaris::{exit, framestat, putnum, puts, spawn, taskstat, wait};

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    let warm = spawn(b"noop");
    if warm != 0 {
        let _ = wait(warm);
    }
    let (live0, spawned0) = taskstat();
    let (total0, free0) = framestat();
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
    let (total1, free1) = framestat();
    let born = spawned1 - spawned0;
    let frames_ok = free1 >= free0 && total1 == total0;
    if ok && born >= 100 && live1 <= live0 + 2 && live1 < 16 && frames_ok {
        puts("slots: ok live=");
        putnum(live1);
        puts(" spawned=");
        putnum(born);
        puts("\n");
        puts("frames: ok free=");
        putnum(free1);
        puts(" of ");
        putnum(total1);
        puts("\n");
        exit(0)
    }
    puts("slots: fail live=");
    putnum(live1);
    puts(" born=");
    putnum(born);
    puts(" frames=");
    putnum(free0.saturating_sub(free1));
    puts("\n");
    exit(1)
}
