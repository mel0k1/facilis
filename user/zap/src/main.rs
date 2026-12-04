#![no_std]
#![no_main]

use simplex_api::{
    close, exit, open, putnum, puts, read_fd, readfile, spawnex, wait, write_res, MODE_RDONLY,
    MODE_WRONLY, O_CREAT,
};

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    let fdw = open(b"tmp/zdata", MODE_WRONLY | O_CREAT);
    if fdw == u64::MAX {
        puts("zap: no tmp\n");
        exit(1)
    }
    write_res(fdw, b"ZOMBIEDATA");
    let fdr = open(b"tmp/zdata", MODE_RDONLY);
    if fdr == u64::MAX {
        puts("zap: reopen fail\n");
        exit(1)
    }
    let pid = spawnex(b"zapkill", &[]);
    if pid == 0 {
        puts("zap: spawn fail\n");
        exit(1)
    }
    wait(pid);
    let mut b = [0u8; 32];
    let n = readfile(b"tmp/zdata", &mut b);
    if n == u64::MAX {
        puts("zap: path gone ok\n");
    } else {
        puts("zap: path still there\n");
        exit(1)
    }
    let n2 = read_fd(fdr, &mut b);
    if n2 == 10 && &b[..10] == b"ZOMBIEDATA" {
        puts("zap: fd read ok\n");
    } else {
        puts("zap: fd read fail n2=");
        putnum(n2);
        puts("\n");
        exit(1)
    }
    let _ = close(fdw);
    let _ = close(fdr);
    puts("zap: closed, freed\n");
    exit(0)
}
