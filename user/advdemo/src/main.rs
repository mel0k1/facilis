#![no_std]
#![no_main]

use simplex_api::{
    close, exit, fdinfo, pipe2, putnum, puts, read_fd, spawn_adv, wait,
};

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    let (rd, wr) = pipe2();
    if rd == 0 || wr == 0 {
        puts("adv: pipe fail\n");
        exit(1)
    }
    let h = fdinfo(wr) >> 16;
    let pid = spawn_adv(b"advchild", &[b"7"], h, 2);
    if pid == 0 {
        puts("adv: spawn fail\n");
        exit(1)
    }
    let _ = close(wr);
    let mut total = 0u64;
    let mut acc = 0u32;
    let mut lines = 0u32;
    let mut buf = [0u8; 64];
    loop {
        let n = read_fd(rd, &mut buf);
        if n == u64::MAX || n == 0 {
            break;
        }
        for &c in &buf[..n as usize] {
            if c.is_ascii_digit() {
                acc = acc * 10 + (c - b'0') as u32;
            } else if acc > 0 {
                total += acc as u64;
                lines += 1;
                acc = 0;
            }
        }
    }
    let _ = close(rd);
    let code = wait(pid);
    if total == 28 && lines == 7 && code == 0 {
        puts("adv: args+pipe ok\n");
        exit(0)
    }
    puts("adv: fail sum=");
    putnum(total);
    puts(" lines=");
    putnum(lines as u64);
    puts(" code=");
    putnum(code);
    puts("\n");
    exit(1)
}
