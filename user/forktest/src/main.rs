#![no_std]
#![no_main]

use vulgaris::{exit, fork, puts, putnum, wait};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let secret = 41u64;
    let child = fork();
    if child == 0 {
        let grown = secret + 1;
        puts("forktest: child sees ");
        putnum(grown);
        puts("\n");
        exit(7)
    }
    let code = wait(child);
    puts("forktest: parent code ");
    putnum(code);
    puts(" secret ");
    putnum(secret);
    puts("\n");
    exit(0)
}
