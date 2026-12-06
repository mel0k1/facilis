#![no_std]
#![no_main]

use vulgaris::{
    exit, fork, getpgid, putnum, puts, setsid, sleep, tcgetpgrp, tcsetpgrp, wait,
};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let child = fork();
    if child == 0 {
        let sid = setsid();
        if sid == u64::MAX {
            puts("pgrp: fail setsid\n");
            exit(2)
        }
        let pg = getpgid(0);
        if pg != sid {
            puts("pgrp: fail grp\n");
            exit(2)
        }
        puts("pgrp: child sid ");
        putnum(sid);
        puts("\n");
        puts("pgrp: child grp ok\n");
        exit(0)
    }
    sleep(50);
    let g = getpgid(child);
    if g == u64::MAX {
        puts("pgrp: fail getpgid\n");
        exit(1)
    }
    if tcsetpgrp(g) != 0 {
        puts("pgrp: fail tcset\n");
        exit(1)
    }
    if tcgetpgrp() != g {
        puts("pgrp: fail tcget\n");
        exit(1)
    }
    puts("pgrp: tc ok\n");
    let _ = tcsetpgrp(getpgid(0));
    let code = wait(child);
    puts("pgrp: child code ");
    putnum(code);
    puts("\n");
    puts("pgrp: ok\n");
    exit(0)
}
