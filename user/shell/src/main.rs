#![no_std]
#![no_main]

use simplex_api::{exit, pipe, putnum, puts, read, spawn, spawn_in, wait, write};

const CMDS: &[&[u8]] = &[b"hello", b"fetch", b"clock", b"gen", b"sum"];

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
    puts("facilis shell ready\n");
    let mut line = [0u8; 32];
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
        let cmd = &line[..len];
        if cmd == b"exit" {
            exit(0)
        }
        if cmd == b"pipe" {
            let h = pipe();
            if h == 0 {
                puts("shell: pipe failed\n");
                continue;
            }
            let w = spawn_in(b"gen", h, 1);
            let r = spawn_in(b"sum", h, 0);
            if w == 0 || r == 0 {
                puts("shell: spawn failed\n");
                continue;
            }
            wait(w);
            wait(r);
            puts("[shell] pipe done\n");
            continue;
        }
        if CMDS.iter().any(|c| *c == cmd) {
            let pid = spawn(cmd);
            if pid == 0 {
                puts("shell: spawn failed\n");
                continue;
            }
            let code = wait(pid);
            puts("[shell] exit ");
            putnum(code);
            puts("\n");
            continue;
        }
        if cmd.is_empty() {
            continue;
        }
        puts("shell: unknown command\n");
    }
}
