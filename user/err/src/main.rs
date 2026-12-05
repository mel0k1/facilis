#![no_std]
#![no_main]

use simplex_api::{
    close, errno, exit, open, putnum, puts, strerror, write, MODE_RDONLY,
};

fn report() {
    puts("errno=");
    putnum(errno() as u64);
    puts(" (");
    puts(strerror(errno()));
    puts(")\n");
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    // nonexistent path -> ENOENT
    puts("err: open /nope ");
    let fd = open(b"/nope", 0);
    report();

    // write to a read-only fd -> EACCES
    let f = open(b"/bin/hello", MODE_RDONLY);
    if f == u64::MAX {
        puts("err: open /bin/hello failed\n");
        exit(1);
    }
    let r = write(f, b"x");
    puts("err: write rdonly ret=");
    puts(if r == u64::MAX { "-1" } else { ">=0" });
    puts(" ");
    report();

    // bad descriptor -> EBADF
    let r2 = close(999);
    puts("err: close 999 ret=");
    puts(if r2 == u64::MAX { "-1" } else { ">=0" });
    puts(" ");
    report();

    puts("err: ok\n");
    exit(0)
}

