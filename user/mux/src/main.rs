#![no_std]
#![no_main]

use simplex_api::{
    close, exit, mutex_create, mutex_lock, mutex_unlock, open, putnum, puts, spawnex, wait,
    write_res, MODE_WRONLY, O_CREAT,
};

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    let m = mutex_create();
    if m == 0 {
        puts("mux: create fail\n");
        exit(1)
    }
    if mutex_lock(m) != 0 || mutex_lock(m) != 0 {
        puts("mux: recursive lock fail\n");
        exit(1)
    }
    if mutex_unlock(m) != 0 || mutex_unlock(m) != 0 {
        puts("mux: recursive unlock fail\n");
        exit(1)
    }
    if mutex_lock(m) != 0 {
        puts("mux: lock fail\n");
        exit(1)
    }
    let mut hs = [0u8; 20];
    let hn = simplex_api::num_str(m, &mut hs);
    let h = &hs[20 - hn..];
    let p = spawnex(b"muxchild", &[h, b"1"]);
    if p == 0 {
        puts("mux: spawn fail\n");
        exit(1)
    }
    let code = wait(p);
    let _ = mutex_unlock(m);
    if code != 0 {
        puts("mux: owner fail\n");
        exit(1)
    }
    puts("mux: recursion ok\n");
    puts("mux: owner ok\n");
    let fd = open(b"tmp/muxcount", MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        puts("mux: count open fail\n");
        exit(1)
    }
    write_res(fd, &0u64.to_le_bytes());
    let _ = close(fd);
    let c1 = spawnex(b"muxchild", &[h, b"2"]);
    let c2 = spawnex(b"muxchild", &[h, b"2"]);
    if c1 == 0 || c2 == 0 {
        puts("mux: spawn fail\n");
        exit(1)
    }
    let r1 = wait(c1);
    let r2 = wait(c2);
    if r1 != 0 || r2 != 0 {
        puts("mux: contention fail\n");
        exit(1)
    }
    let mut b = [0u8; 8];
    let n = simplex_api::readfile(b"tmp/muxcount", &mut b);
    if n != 8 {
        puts("mux: count fail\n");
        exit(1)
    }
    let v = u64::from_le_bytes(b.try_into().unwrap_or([0; 8]));
    puts("mux: locked=");
    putnum(v);
    puts("\n");
    exit(0)
}
