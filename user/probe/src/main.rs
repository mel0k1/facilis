#![no_std]
#![no_main]

use simplex_api::{exit, fdinfo, puts_fd, read_fd, write_res, FD_PIPE};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let x0 = fdinfo(0);
    let x1 = fdinfo(1);
    let k0 = x0 & 0xFF;
    let r0 = (x0 >> 8) & 0xFF;
    let k1 = x1 & 0xFF;
    let r1 = (x1 >> 8) & 0xFF;
    if k0 == FD_PIPE && r0 & 1 != 0 && r0 & 2 == 0 {
        let b = [0u8; 1];
        let res = write_res(0, &b);
        if res == u64::MAX {
            puts_fd(1, "fd0 write denied\n");
        } else {
            puts_fd(1, "fd0 write ALLOWED, rights broken\n");
        }
    } else if k1 == FD_PIPE && r1 & 2 != 0 && r1 & 1 == 0 {
        let mut b = [0u8; 1];
        let res = read_fd(1, &mut b);
        if res == u64::MAX {
            puts_fd(2, "fd1 read denied\n");
        } else {
            puts_fd(2, "fd1 read ALLOWED, rights broken\n");
        }
        let ok = write_res(1, &b"ok\n"[..]);
        if ok == u64::MAX {
            puts_fd(2, "fd1 write broken\n");
        }
    } else {
        puts_fd(2, "probe: no pipe end\n");
    }
    exit(0)
}
