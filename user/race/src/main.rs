#![no_std]
#![no_main]

use simplex_api::{
    close, exit, num_str, open, putnum, puts, readfile, sem_create, spawnex, wait, write_res,
    MODE_WRONLY, O_CREAT,
};

fn reset_counter() -> u64 {
    let fd = open(b"tmp/counter", MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        return u64::MAX;
    }
    let n = write_res(fd, &0u64.to_le_bytes());
    let _ = close(fd);
    n
}

fn read_counter() -> u64 {
    let mut buf = [0u8; 8];
    let n = readfile(b"tmp/counter", &mut buf);
    if n == u64::MAX {
        return u64::MAX;
    }
    u64::from_le_bytes(buf.try_into().unwrap_or([0; 8]))
}

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    if reset_counter() == u64::MAX {
        puts("race: no tmp dir\n");
        exit(1)
    }
    let sem = sem_create(1);
    if sem == 0 {
        puts("race: sem failed\n");
        exit(1)
    }
    let mut hs = [0u8; 20];
    let hn = num_str(sem, &mut hs);
    let w1 = spawnex(b"counter", &[&hs[20 - hn..]]);
    let w2 = spawnex(b"counter", &[&hs[20 - hn..]]);
    if w1 == 0 || w2 == 0 {
        puts("race: spawn failed\n");
        exit(1)
    }
    wait(w1);
    wait(w2);
    puts("race: locked=");
    putnum(read_counter());
    puts("\n");
    if reset_counter() == u64::MAX {
        puts("race: reset failed\n");
        exit(1)
    }
    let u1 = spawnex(b"counter", &[b"0"]);
    let u2 = spawnex(b"counter", &[b"0"]);
    if u1 == 0 || u2 == 0 {
        puts("race: spawn failed\n");
        exit(1)
    }
    wait(u1);
    wait(u2);
    puts("race: unsync=");
    putnum(read_counter());
    puts("\n");
    exit(0)
}
