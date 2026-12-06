#![no_std]
#![no_main]

use vulgaris::{exit, fork, putnum, puts, read_fd, setpgid, sigaction, wait};

unsafe extern "sysv64" fn on_ttin(sig: u64) {
    puts("ttin: sig ");
    putnum(sig);
    puts(" caught\n");
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let child = fork();
    if child == 0 {
        unsafe { sigaction(21, on_ttin as usize) };
        if setpgid(0, 0) != 0 {
            puts("ttin: fail setpgid\n");
            exit(2)
        }
        let mut buf = [0u8; 8];
        let n = read_fd(0, &mut buf);
        if n == u64::MAX {
            puts("ttin: read eio\n");
            exit(0)
        }
        puts("ttin: read success\n");
        exit(1)
    }
    let code = wait(child);
    puts("ttin: child code ");
    putnum(code);
    puts("\n");
    puts("ttin: ok\n");
    exit(0)
}
