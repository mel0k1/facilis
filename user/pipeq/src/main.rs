#![no_std]
#![no_main]

use vulgaris::{exit, fork, pipe2, puts, read_fd, sleep, wait, write_res};

fn show(b: &[u8]) {
    puts(core::str::from_utf8(b).unwrap_or("?"));
    puts("]\n");
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let (rd, wr) = pipe2();
    let mut buf = [0u8; 16];
    let c1 = fork();
    if c1 == 0 {
        let n = read_fd(rd, &mut buf);
        puts("pipeq: first got [");
        show(&buf[..n as usize]);
        exit(0)
    }
    // let c1 reach read_fd and queue first: the wake order must be FIFO
    sleep(100);
    let c2 = fork();
    if c2 == 0 {
        let n = read_fd(rd, &mut buf);
        puts("pipeq: second got [");
        show(&buf[..n as usize]);
        exit(0)
    }
    sleep(100);
    write_res(wr, b"alpha");
    sleep(50);
    write_res(wr, b"beta");
    let _ = wait(c1);
    let _ = wait(c2);
    puts("pipeq: ok\n");
    exit(0)
}
