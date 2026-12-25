#![no_std]
#![no_main]

use vulgaris::{args, close, exit, getpid, putnum, readfile, recvfrom, sendto, sleep, socket, puts};

const GW: u32 = 0x0A00_0202; // 10.0.2.2, the slirp gateway answers echo
const COUNT: u64 = 3;
const PAYLOAD: [u8; 16] = *b"facilis-ping....";

fn putip(ip: u32) {
    let o = ip.to_be_bytes();
    putnum(o[0] as u64);
    vulgaris::puts(".");
    putnum(o[1] as u64);
    vulgaris::puts(".");
    putnum(o[2] as u64);
    vulgaris::puts(".");
    putnum(o[3] as u64);
}

fn uptime_ms() -> u64 {
    let mut buf = [0u8; 32];
    let n = readfile(b"/proc/uptime", &mut buf) as usize;
    let n = n.min(buf.len());
    let mut v: u64 = 0;
    for &c in buf[..n].iter() {
        if !c.is_ascii_digit() {
            break;
        }
        v = v * 10 + (c - b'0') as u64;
    }
    v
}

fn parse_ip(s: &[u8]) -> Option<u32> {
    let mut parts = [0u32; 4];
    let mut np = 0usize;
    let mut cur: u32 = 0;
    let mut any = false;
    for &c in s {
        if c == b'.' {
            if !any || np >= 3 {
                return None;
            }
            parts[np] = cur;
            np += 1;
            cur = 0;
            any = false;
        } else if c.is_ascii_digit() {
            cur = cur * 10 + (c - b'0') as u32;
            if cur > 255 {
                return None;
            }
            any = true;
        } else {
            return None;
        }
    }
    if !any || np != 3 {
        return None;
    }
    parts[3] = cur;
    Some((parts[0] << 24) | (parts[1] << 16) | (parts[2] << 8) | parts[3])
}

#[no_mangle]
pub extern "C" fn _start(argc: u64, argv: *const *const u8, _envp: *const *const u8) -> ! {
    let a = args(argc, argv);
    let ip = match a.get(1) {
        Some(s) => match parse_ip(s) {
            Some(v) => v,
            None => {
                puts("ping: bad ip\n");
                exit(1)
            }
        },
        None => GW,
    };
    let ident = (getpid() & 0xFFFF) as u64;
    let fd = socket(3, ident);
    if fd == u64::MAX {
        puts("ping: socket fail\n");
        exit(1)
    }
    puts("ping: ");
    putip(ip);
    puts(" ident=");
    putnum(ident);
    puts("\n");
    let mut buf = [0u8; 64];
    let mut aux = [0u8; 6];
    let mut ok = 0u64;
    for seq in 1..=COUNT {
        let t0 = uptime_ms();
        let sent = sendto(fd, &PAYLOAD, ip, ident as u16);
        if sent != PAYLOAD.len() as u64 {
            puts("ping: send fail\n");
            continue;
        }
        let n = recvfrom(fd, &mut buf, &mut aux);
        if n == u64::MAX || n == 0 {
            puts("ping: seq=");
            putnum(seq);
            puts(" timeout\n");
            continue;
        }
        let dt = uptime_ms() - t0;
        puts("ping: seq=");
        putnum(seq);
        puts(" time=");
        putnum(dt);
        puts(" ms\n");
        ok += 1;
        if seq != COUNT {
            sleep(1000);
        }
    }
    let _ = close(fd);
    puts("ping: ");
    putnum(COUNT);
    puts(" sent, ");
    putnum(ok);
    puts(" ok, ");
    putnum(COUNT - ok);
    puts(" lost\n");
    if ok == COUNT {
        puts("ping: ok\n");
        exit(0)
    }
    exit(1)
}
