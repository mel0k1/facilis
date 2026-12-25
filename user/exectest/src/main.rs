#![no_std]
#![no_main]

use vulgaris::{execve, exit, puts};

fn fail(stage: &str) -> ! {
    puts("exec: fail ");
    puts(stage);
    puts("\n");
    exit(1)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    // a missing program must fail the call cleanly, not kill the task
    if execve(b"nosuchprog", &[b"nosuchprog"], &[]) == 0 {
        fail("enoent")
    }
    puts("exec: enoent ok\n");

    // direct exec: this image is replaced by echoargs; argv[0] plus one
    // argument must come through the new image. on success nothing below runs
    if execve(b"echoargs", &[b"echoargs", b"hello-exec"], &[]) != 0 {
        puts("exec: fail exec\n");
        exit(7)
    }
    puts("exec: fail returned\n");
    exit(1)
}
