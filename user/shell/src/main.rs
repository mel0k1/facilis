#![no_std]
#![no_main]

use vulgaris::{
    close, exit, fdinfo, pipe2, putnum, puts, rmtree, sigaction, spawn_in, spawnex, unlink, wait, EINTR,
    write, read, rename,
};

const CMDS: &[&[u8]] = &[
    b"hello", b"fetch", b"clock", b"gen", b"sum", b"ls", b"cat", b"fdump", b"mkfile", b"race",
    b"zap", b"cv", b"pw", b"lnk", b"mux", b"slots", b"noop", b"crash",
    b"crashgp", b"adv", b"heap", b"smash", b"err", b"forktest", b"pipeq", b"mount", b"sigrestart", b"wpfork", b"proctest", b"memmap", b"pgrp", b"ttin", b"rt", b"umnt", b"shm", b"stp", b"proc", b"fifo", b"mmapf", b"cworld", b"cstdio", b"csig",
    b"csgv", b"cill", b"spin", b"sigok", b"iov", b"fuzz", b"sigmask", b"poll", b"sgrow", b"rammount",
    b"nettest",
    b"ping",
    b"exectest",
    b"dynspawn",
    b"pathtest",
];

unsafe extern "sysv64" fn on_int(_sig: u64) {}

fn read_char() -> u8 {
    let mut b = [0u8; 1];
    loop {
        let n = read(&mut b);
        if n == 1 {
            return b[0];
        }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe { sigaction(vulgaris::SIGINT, on_int as usize) };
    puts("facilis shell ready\n");
    let mut line = [0u8; 64];
    loop {
        puts("> ");
        let mut len = 0usize;
        loop {
            let c = read_char();
            if c == 0x08 {
                if len > 0 {
                    len -= 1;
                    write(1, &[0x08, b' ', 0x08]);
                }
                continue;
            }
            write(1, &[c]);
            if c == b'\n' {
                break;
            }
            if len < line.len() {
                line[len] = c;
                len += 1;
            }
        }
        let mut words: [&[u8]; 8] = [&b""[..]; 8];
        let mut nw = 0usize;
        let mut start: Option<usize> = None;
        for i in 0..=len {
            if i == len || line[i] == b' ' {
                if let Some(s) = start {
                    if nw < 8 && i > s {
                        words[nw] = &line[s..i];
                        nw += 1;
                    }
                    start = None;
                }
            } else if start.is_none() {
                start = Some(i);
            }
        }
        if nw == 0 {
            continue;
        }
        let cmd = words[0];
        if cmd == b"exit" {
            exit(0)
        }
        if cmd == b"pipe" {
            let (rd, wr) = pipe2();
            if rd == 0 || wr == 0 {
                puts("shell: pipe failed\n");
                continue;
            }
            let h = fdinfo(wr) >> 16;
            let w = spawn_in(b"gen", h, 1);
            let r = spawn_in(b"sum", h, 0);
            if w == 0 || r == 0 {
                puts("shell: spawn failed\n");
                close(wr);
                close(rd);
                continue;
            }
            close(wr);
            close(rd);
            wait(w);
            wait(r);
            puts("[shell] pipe done\n");
            continue;
        }
        if cmd == b"rights" {
            let (rd, wr) = pipe2();
            if rd == 0 || wr == 0 {
                puts("shell: pipe failed\n");
                continue;
            }
            let h = fdinfo(wr) >> 16;
            let w = spawn_in(b"probe", h, 1);
            if w == 0 {
                puts("shell: spawn failed\n");
                close(wr);
                close(rd);
                continue;
            }
            close(wr);
            wait(w);
            let r = spawn_in(b"probe", h, 0);
            if r == 0 {
                puts("shell: spawn failed\n");
                close(rd);
                continue;
            }
            close(rd);
            wait(r);
            puts("[shell] rights ok\n");
            continue;
        }
        if cmd == b"rm" && nw == 3 && words[1] == b"-r" {
            if rmtree(words[2]) == 0 {
                puts("rm: ok\n");
            } else {
                puts("rm: fail\n");
            }
            continue;
        }
        if cmd == b"rm" && nw == 2 {
            if unlink(words[1]) == 0 {
                puts("rm: ok\n");
            } else {
                puts("rm: fail\n");
            }
            continue;
        }
        if cmd == b"mv" && nw == 3 {
            if rename(words[1], words[2]) == 0 {
                puts("mv: ok\n");
            } else {
                puts("mv: fail\n");
            }
            continue;
        }
        if CMDS.iter().any(|c| *c == cmd) {
            let pid = spawnex(cmd, &words[1..nw]);
            if pid == 0 {
                puts("shell: spawn failed\n");
                continue;
            }
            let mut code = wait(pid);
            while code == EINTR {
                code = wait(pid);
            }
            puts("[shell] exit ");
            putnum(code);
            puts("\n");
            continue;
        }
        puts("shell: unknown command\n");
    }
}
