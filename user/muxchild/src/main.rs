#![no_std]
#![no_main]

use simplex_api::{
    args, close, exit, mutex_lock, mutex_trylock, mutex_unlock, open, parse_u64, readfile,
    write_res, MODE_WRONLY,
};

#[no_mangle]
pub extern "C" fn _start(argc: u64, argv: *const *const u8, _envp: *const *const u8) -> ! {
    let a = args(argc, argv);
    let h = a.get(1).map(|s| parse_u64(s)).unwrap_or(0);
    let phase = a.get(2).map(|s| parse_u64(s)).unwrap_or(0);
    if h == 0 {
        exit(1)
    }
    if phase == 1 {
        let t = mutex_trylock(h);
        let u = mutex_unlock(h);
        if t == u64::MAX && u == u64::MAX {
            exit(0)
        }
        exit(1)
    }
    if mutex_lock(h) != 0 {
        exit(1)
    }
    let mut b = [0u8; 8];
    let n = readfile(b"tmp/muxcount", &mut b);
    if n != 8 {
        let _ = mutex_unlock(h);
        exit(1)
    }
    let v = u64::from_le_bytes(b.try_into().unwrap_or([0; 8]));
    let fd = open(b"tmp/muxcount", MODE_WRONLY);
    if fd == u64::MAX {
        let _ = mutex_unlock(h);
        exit(1)
    }
    write_res(fd, &(v + 1).to_le_bytes());
    let _ = close(fd);
    if mutex_unlock(h) != 0 {
        exit(1)
    }
    exit(0)
}
