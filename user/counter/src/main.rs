#![no_std]
#![no_main]

use simplex_api::{
    args, close, exit, open, parse_u64, readfile, sem_post, sem_wait, write_res, yield_now,
    MODE_WRONLY, O_CREAT,
};

#[no_mangle]
pub extern "C" fn _start(argc: u64, argv: *const *const u8, _envp: *const *const u8) -> ! {
    let args = args(argc, argv);
    let sem = args
        .get(1)
        .map(|a| parse_u64(a))
        .unwrap_or(0);
    if sem != 0 {
        let r = sem_wait(sem);
        if r == u64::MAX {
            exit(1)
        }
    }
    let mut buf = [0u8; 8];
    let n = readfile(b"tmp/counter", &mut buf);
    if n == u64::MAX {
        if sem != 0 {
            sem_post(sem);
        }
        exit(1)
    }
    let v = u64::from_le_bytes(buf.try_into().unwrap_or([0; 8]));
    yield_now();
    let nv = v + 1;
    let fd = open(b"tmp/counter", MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        if sem != 0 {
            sem_post(sem);
        }
        exit(1)
    }
    write_res(fd, &nv.to_le_bytes());
    let _ = close(fd);
    if sem != 0 {
        sem_post(sem);
    }
    exit(0)
}
