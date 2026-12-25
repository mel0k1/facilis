#![no_std]
#![no_main]

use vulgaris::{
    close, exit, mkdir, open, putnum, puts, read_fd, write_res, MODE_RDONLY, MODE_WRONLY, O_CREAT,
};

// the old 64-byte linux-block path cap broke trees deeper than that; this
// builds a 78-byte path (components stay under the fs 16-byte name limit),
// creates it through mkdir and exercises open/write/read on the deep file
#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut path = [0u8; 96];
    let mut n = 0;
    let head = b"tmp/";
    path[..head.len()].copy_from_slice(head);
    n += head.len();
    for i in 0..16u64 {
        let seg = [b'd', b'0' + (i / 10) as u8, b'0' + (i % 10) as u8, b'/'];
        path[n..n + 4].copy_from_slice(&seg);
        n += 4;
    }
    let file = b"deepfile12";
    path[n..n + file.len()].copy_from_slice(file);
    n += file.len();

    // mkdir every level starting at the root component; existing dirs are fine
    for i in 3..=n {
        if path[i] == b'/' {
            let _ = mkdir(&path[..i]);
        }
    }
    let total = n;
    puts("path: len ");
    putnum(total as u64);
    puts("\n");
    if total <= 64 {
        puts("path: fail depth\n");
        exit(1)
    }
    let fd = open(&path[..n], MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        puts("path: fail open\n");
        exit(1)
    }
    let msg = b"deep write ok";
    if write_res(fd, msg) != msg.len() as u64 {
        puts("path: fail write\n");
        exit(1)
    }
    let _ = close(fd);
    let fd = open(&path[..n], MODE_RDONLY);
    if fd == u64::MAX {
        puts("path: fail reopen\n");
        exit(1)
    }
    let mut buf = [0u8; 32];
    let got = read_fd(fd, &mut buf) as usize;
    let _ = close(fd);
    if got != msg.len() || &buf[..got] != msg {
        puts("path: fail match\n");
        exit(1)
    }
    puts("path: deep ok\n");
    puts("path: ok\n");
    exit(0)
}
