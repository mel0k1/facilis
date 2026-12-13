#![no_std]
#![no_main]

use vulgaris::{
    close, cv_broadcast, cv_create, cv_waiters, exit, num_str, open, putnum, puts, readfile,
    sem_create, spawnex, wait, write_res, yield_now, MODE_WRONLY, O_CREAT,
};

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    let fd = open(b"tmp/cvcount", MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        puts("cv: no tmp\n");
        exit(1)
    }
    write_res(fd, &0u64.to_le_bytes());
    let _ = close(fd);
    let fd = open(b"tmp/cvflag", MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        puts("cv: no flag file\n");
        exit(1)
    }
    write_res(fd, &0u64.to_le_bytes());
    let _ = close(fd);
    let cv = cv_create();
    let m = sem_create(1);
    if cv == 0 || m == 0 {
        puts("cv: create fail\n");
        exit(1)
    }
    let mut cbuf = [0u8; 20];
    let cn = num_str(cv, &mut cbuf);
    let mut mbuf = [0u8; 20];
    let mn = num_str(m, &mut mbuf);
    let w1 = spawnex(b"cvwaiter", &[&cbuf[20 - cn..], &mbuf[20 - mn..]]);
    let w2 = spawnex(b"cvwaiter", &[&cbuf[20 - cn..], &mbuf[20 - mn..]]);
    if w1 == 0 || w2 == 0 {
        puts("cv: spawn fail\n");
        exit(1)
    }
    // deterministic handshake: both waiters are inside cv_wait exactly when
    // the kernel reports two blocked tasks, so the broadcast cannot be lost
    // no matter how the two cpus interleave.
    while cv_waiters(cv) < 2 {
        yield_now();
    }
    let fd = open(b"tmp/cvflag", MODE_WRONLY);
    if fd == u64::MAX {
        puts("cv: flag open fail\n");
        exit(1)
    }
    write_res(fd, &1u64.to_le_bytes());
    let _ = close(fd);
    cv_broadcast(cv);
    wait(w1);
    wait(w2);
    let mut b = [0u8; 8];
    let n = readfile(b"tmp/cvcount", &mut b);
    if n == u64::MAX {
        puts("cv: count read fail\n");
        exit(1)
    }
    let v = u64::from_le_bytes(b.try_into().unwrap_or([0; 8]));
    puts("cv: woken=");
    putnum(v);
    puts("\n");
    exit(0)
}
