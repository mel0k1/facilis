#![no_std]
#![no_main]

use vulgaris::{
    close, exit, fsync, mkdir, open, putnum, puts, read_fd, write_res, MODE_RDONLY, MODE_WRONLY,
    O_CREAT,
};

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    let m = mkdir(b"tmp");
    if m == 0 {
        puts("mkfile: mkdir ok\n");
    } else {
        puts("mkfile: mkdir fail\n");
    }
    let mut buf = [0u8; 600];
    for (i, b) in buf.iter_mut().enumerate() {
        *b = if i >= 300 && i < 308 {
            b"FATCHAIN"[i - 300]
        } else if i >= 500 && i < 507 {
            b"WRITEOK"[i - 500]
        } else {
            b'a' + (i % 26) as u8
        };
    }
    let fd = open(b"tmp/note", MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        puts("mkfile: open failed\n");
        exit(1)
    }
    let n = write_res(fd, &buf);
    if n != 600 {
        puts("mkfile: short write\n");
        exit(1)
    }
    if fsync(fd) != 0 {
        puts("mkfile: fsync failed\n");
        exit(1)
    }
    puts("mkfile: fsync ok\n");
    let _ = close(fd);
    let fd2 = open(b"tmp/note", MODE_RDONLY);
    if fd2 == u64::MAX {
        puts("mkfile: reopen failed\n");
        exit(1)
    }
    let mut rb = [0u8; 700];
    let n2 = read_fd(fd2, &mut rb);
    let _ = close(fd2);
    if n2 != 600 || rb[..600] != buf[..600] {
        puts("mkfile: mismatch\n");
        exit(1)
    }
    puts("mkfile: wrote 600 read ");
    putnum(n2);
    puts(" match ok\n");

    let s1 = mkdir(b"tmp/sub");
    let s2 = mkdir(b"tmp/sub/deep");
    if s1 != 0 || s2 != 0 {
        puts("mkfile: mkdir sub fail\n");
        exit(1)
    }
    let f1 = open(b"tmp/sub/y", MODE_WRONLY | O_CREAT);
    if f1 == u64::MAX {
        puts("mkfile: sub/y fail\n");
        exit(1)
    }
    write_res(f1, b"SUBYVAL\n");
    let _ = close(f1);
    let f2 = open(b"tmp/sub/deep/x", MODE_WRONLY | O_CREAT);
    if f2 == u64::MAX {
        puts("mkfile: deep/x fail\n");
        exit(1)
    }
    write_res(f2, b"DEEPXVAL\n");
    let _ = close(f2);
    puts("mkfile: tree ok\n");
    exit(0)
}
