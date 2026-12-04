#![no_std]
#![no_main]

use simplex_api::{
    args, close, cv_wait, exit, open, parse_u64, readfile, sem_post, sem_wait, write_res,
    yield_now, MODE_WRONLY,
};

#[no_mangle]
pub extern "C" fn _start(argc: u64, argv: *const *const u8, _envp: *const *const u8) -> ! {
    let args = args(argc, argv);
    let cv = args.get(1).map(|a| parse_u64(a)).unwrap_or(0);
    let m = args.get(2).map(|a| parse_u64(a)).unwrap_or(0);
    if cv == 0 || m == 0 {
        exit(1)
    }
    let _ = sem_wait(m);
    let mut b = [0u8; 8];
    let n = readfile(b"tmp/cvflag", &mut b);
    if n == u64::MAX {
        let _ = sem_post(m);
        exit(1)
    }
    let flag = u64::from_le_bytes(b.try_into().unwrap_or([0; 8]));
    if flag == 0 {
        // predicate not ready yet: release the mutex and park on the cv
        let r = cv_wait(cv, m);
        if r == u64::MAX {
            exit(1)
        }
        let _ = sem_wait(m);
    }
    // predicate true: bump the counter under the mutex
    let n = readfile(b"tmp/cvcount", &mut b);
    if n == u64::MAX {
        let _ = sem_post(m);
        exit(1)
    }
    let v = u64::from_le_bytes(b.try_into().unwrap_or([0; 8]));
    yield_now();
    let fd = open(b"tmp/cvcount", MODE_WRONLY);
    if fd == u64::MAX {
        let _ = sem_post(m);
        exit(1)
    }
    write_res(fd, &(v + 1).to_le_bytes());
    let _ = close(fd);
    let _ = sem_post(m);
    exit(0)
}
