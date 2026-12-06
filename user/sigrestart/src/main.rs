#![no_std]
#![no_main]

use vulgaris::{
    exit, fork, kill, pipe2, puts, read_fd, sigaction_f, sleep, wait, write_res, SA_RESTART, SIGUSR1,
};

extern "C" fn on_usr1(_sig: u64) {
    puts("sigrestart: handler ran\n");
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let (rd, wr) = pipe2();
    let child = fork();
    if child == 0 {
        sigaction_f(SIGUSR1, on_usr1 as usize, SA_RESTART);
        let mut buf = [0u8; 8];
        let n = read_fd(rd, &mut buf);
        if n == u64::MAX || n == vulgaris::EINTR {
            puts("sigrestart: eintr\n");
            exit(2)
        }
        puts("sigrestart: read restarted\n");
        exit(0)
    }
    sleep(100);
    kill(child, SIGUSR1);
    sleep(100);
    write_res(wr, b"go");
    let _ = wait(child);
    puts("sigrestart: ok\n");
    exit(0)
}
