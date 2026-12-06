#![no_std]
#![no_main]

use vulgaris::{
    close, exit, fork, getpid, getppid, kill, open, putnum, puts, read_fd, sleep, wait, MODE_RDONLY,
};

fn path_of(buf: &mut [u8], prefix: &[u8], v: u64) -> usize {
    buf[..prefix.len()].copy_from_slice(prefix);
    let mut tmp = [0u8; 20];
    let mut n = 0;
    let mut x = v;
    if x == 0 {
        tmp[0] = b'0';
        n = 1;
    }
    while x > 0 {
        tmp[n] = b'0' + (x % 10) as u8;
        x /= 10;
        n += 1;
    }
    for i in 0..n {
        buf[prefix.len() + i] = tmp[n - 1 - i];
    }
    prefix.len() + n
}

fn slurp(path: &[u8], buf: &mut [u8]) -> usize {
    let fd = open(path, MODE_RDONLY);
    if fd == u64::MAX {
        return usize::MAX;
    }
    let n = read_fd(fd, buf);
    let _ = close(fd);
    if n == u64::MAX {
        return usize::MAX;
    }
    n as usize
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    if needle.len() > hay.len() {
        return false;
    }
    (0..=hay.len() - needle.len()).any(|i| &hay[i..i + needle.len()] == needle)
}

fn fail(stage: &str) -> ! {
    puts("proc: fail ");
    puts(stage);
    puts("\n");
    exit(1)
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let me = getpid();
    let mut pb = [0u8; 32];
    let mut buf = [0u8; 128];
    let mut kb = [0u8; 32];

    let plen = path_of(&mut pb, b"/proc/", me);
    let n = slurp(&pb[..plen], &mut buf);
    if n == usize::MAX {
        fail("self open");
    }
    let len = path_of(&mut kb, b"pid ", me);
    if !contains(&buf[..n], &kb[..len]) {
        fail("self pid");
    }
    puts("proc: self ok\n");

    let child = fork();
    if child == 0 {
        let pp = getppid();
        if pp != me {
            puts("proc: fail getppid\n");
            exit(2)
        }
        let plen = path_of(&mut pb, b"/proc/", pp);
        let n = slurp(&pb[..plen], &mut buf);
        if n == usize::MAX {
            puts("proc: fail parent open\n");
            exit(2)
        }
        let len = path_of(&mut kb, b"pid ", pp);
        if !contains(&buf[..n], &kb[..len]) {
            puts("proc: fail parent pid\n");
            exit(2)
        }
        puts("proc: child ppid ok\n");
        exit(0)
    }
    let code = wait(child);
    if code != 0 {
        puts("proc: fail child code ");
        putnum(code);
        puts("\n");
        exit(1)
    }

    let c2 = fork();
    if c2 == 0 {
        loop {
            sleep(200);
        }
    }
    sleep(100);
    let plen = path_of(&mut pb, b"/proc/", c2);
    let n = slurp(&pb[..plen], &mut buf);
    if n == usize::MAX {
        fail("sleep open");
    }
    if !contains(&buf[..n], b"state sleeping") {
        fail("sleep state");
    }
    puts("proc: sleeping ok\n");
    if kill(c2, 19) != 0 {
        fail("kill stop");
    }
    sleep(50);
    let plen = path_of(&mut pb, b"/proc/", c2);
    let n = slurp(&pb[..plen], &mut buf);
    if n == usize::MAX {
        fail("stop open");
    }
    if !contains(&buf[..n], b"state stopped") {
        puts("proc: got [");
        for i in 0..n.min(64) {
            if buf[i] >= 32 && buf[i] < 127 {
                puts(core::str::from_utf8(&buf[i..i + 1]).unwrap_or("?"));
            }
        }
        puts("]\n");
        fail("stop state");
    }
    puts("proc: stopped ok\n");
    if kill(c2, 18) != 0 {
        fail("kill cont");
    }
    if kill(c2, 15) != 0 {
        fail("kill term");
    }
    let code = wait(c2);
    if code != 143 {
        puts("proc: fail term code ");
        putnum(code);
        puts("\n");
        exit(1)
    }
    puts("proc: cont ok\n");
    puts("proc: ok\n");
    exit(0)
}
