#![no_std]
#![no_main]

use simplex_api::{
    close, exit, lseek, open, pread, pwrite, putnum, puts, read_fd, write_res, MODE_RDONLY,
    MODE_WRONLY, O_CREAT, SEEK_END, SEEK_SET,
};

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    let fd = open(b"tmp/pw", MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        puts("pw: no tmp\n");
        exit(1)
    }
    let n1 = pwrite(fd, b"OFFSET100", 100);
    let n2 = write_res(fd, b"CURSOR");
    let _ = close(fd);
    if n1 != 9 || n2 != 6 {
        puts("pw: write counts bad\n");
        exit(1)
    }
    let fd = open(b"tmp/pw", MODE_RDONLY);
    if fd == u64::MAX {
        puts("pw: reopen fail\n");
        exit(1)
    }
    let mut b = [0u8; 16];
    let p = pread(fd, &mut b[..9], 100);
    let at100 = p == 9 && &b[..9] == b"OFFSET100";
    let head = read_fd(fd, &mut b[..6]);
    let atcur = head == 6 && &b[..6] == b"CURSOR";
    let s = lseek(fd, 100, SEEK_SET);
    let mut b2 = [0u8; 9];
    let n = read_fd(fd, &mut b2);
    let seeked = s == 100 && n == 9 && &b2 == b"OFFSET100";
    let e = lseek(fd, 0, SEEK_END);
    let _ = close(fd);
    if at100 && atcur && seeked && e == 109 {
        puts("pw: pwrite/pread/lseek ok\n");
        exit(0)
    }
    puts("pw: fail n1=");
    putnum(n1);
    puts(" n2=");
    putnum(n2);
    puts(" p=");
    putnum(p);
    puts(" s=");
    putnum(s);
    puts(" e=");
    putnum(e);
    puts("\n");
    exit(1)
}
