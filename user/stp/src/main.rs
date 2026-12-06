#![no_std]
#![no_main]

use vulgaris::{exit, fork, kill, putnum, puts, sleep, wait};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let child = fork();
    if child == 0 {
        puts("stp: child start\n");
        for _ in 0..3 {
            sleep(200);
            puts("stp: child tick\n");
        }
        exit(0)
    }
    sleep(300);
    if kill(child, 19) != 0 {
        puts("stp: fail stop\n");
        exit(1)
    }
    puts("stp: stopped\n");
    sleep(300);
    if kill(child, 18) != 0 {
        puts("stp: fail cont\n");
        exit(1)
    }
    puts("stp: resumed\n");
    let code = wait(child);
    puts("stp: child code ");
    putnum(code);
    puts("\n");
    if code == 0 {
        puts("stp: ok\n");
        exit(0)
    }
    exit(1)
}
