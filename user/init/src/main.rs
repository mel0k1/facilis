#![no_std]
#![no_main]

use simplex_api::{exit, putnum, puts, spawn, wait};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    puts("facilis init: starting fetch\n");
    let pid = spawn(b"fetch");
    let code = wait(pid);
    puts("facilis init: fetch exited with ");
    putnum(code);
    puts("\n");
    puts("facilis init: spawn hello\n");
    let pid = spawn(b"hello");
    let code = wait(pid);
    puts("facilis init: hello exited with ");
    putnum(code);
    puts("\n");
    puts("facilis init: spawn clock\n");
    let pid = spawn(b"clock");
    let code = wait(pid);
    puts("facilis init: clock exited with ");
    putnum(code);
    puts("\n");
    puts("facilis init: spawn shell\n");
    let pid = spawn(b"shell");
    let code = wait(pid);
    puts("facilis init: shell exited with ");
    putnum(code);
    puts("\n");
    exit(0)
}
