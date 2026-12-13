#![no_std]
#![no_main]

use vulgaris::{
    close, exit, num_str, open, putnum, puts, readfile, sem_create, sem_post, sem_wait, spawnex,
    wait, write_res, MODE_WRONLY, O_CREAT,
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

fn argbuf(h: u64, buf: &mut [u8; 20]) -> &[u8] {
    let n = num_str(h, buf);
    &buf[20 - n..]
}

// two counters per phase, released through in/go barrier semaphores instead
// of sleeps: the parent proceeds only when every counter is past its read,
// so the outcome no longer depends on how slow either cpu is.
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
    let inl = sem_create(0);
    let gol = sem_create(0);
    if inl == 0 || gol == 0 {
        puts("race: barrier failed\n");
        exit(1)
    }
    let mut hs = [0u8; 20];
    let mut ib = [0u8; 20];
    let mut gb = [0u8; 20];
    let s_arg = argbuf(sem, &mut hs);
    let i_arg = argbuf(inl, &mut ib);
    let g_arg = argbuf(gol, &mut gb);
    let w1 = spawnex(b"counter", &[s_arg, i_arg, g_arg]);
    let w2 = spawnex(b"counter", &[s_arg, i_arg, g_arg]);
    if w1 == 0 || w2 == 0 {
        puts("race: spawn failed\n");
        exit(1)
    }
    sem_wait(inl);
    sem_post(gol);
    sem_post(gol);
    wait(w1);
    wait(w2);
    puts("race: locked=");
    putnum(read_counter());
    puts("\n");
    if reset_counter() == u64::MAX {
        puts("race: reset failed\n");
        exit(1)
    }
    let inu = sem_create(0);
    let gou = sem_create(0);
    if inu == 0 || gou == 0 {
        puts("race: barrier failed\n");
        exit(1)
    }
    let mut ib2 = [0u8; 20];
    let mut gb2 = [0u8; 20];
    let i2 = argbuf(inu, &mut ib2);
    let g2 = argbuf(gou, &mut gb2);
    let u1 = spawnex(b"counter", &[b"0", i2, g2]);
    let u2 = spawnex(b"counter", &[b"0", i2, g2]);
    if u1 == 0 || u2 == 0 {
        puts("race: spawn failed\n");
        exit(1)
    }
    sem_wait(inu);
    sem_wait(inu);
    sem_post(gou);
    sem_post(gou);
    wait(u1);
    wait(u2);
    puts("race: unsync=");
    putnum(read_counter());
    puts("\n");
    exit(0)
}
