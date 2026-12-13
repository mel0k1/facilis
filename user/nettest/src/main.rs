#![no_std]
#![no_main]

use vulgaris::{close, connect, exit, recvfrom, sendto, socket, puts};

// the slirp gateway: connections to it land on the host's loopback
const GW: u32 = 0x0A00_0202; // 10.0.2.2

fn fail(stage: &str) -> ! {
    puts("net: fail ");
    puts(stage);
    puts("\n");
    exit(1)
}

fn expect(buf: &[u8], want: &[u8]) {
    if buf.len() < want.len() || &buf[..want.len()] != want {
        fail("mismatch");
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    // TCP echo through the gateway: arp + ip + tcp handshake + echo
    let fd = socket(1, 0);
    if fd == u64::MAX {
        fail("tcp socket");
    }
    if connect(fd, GW, 9001) != 0 {
        fail("tcp connect");
    }
    if sendto(fd, b"ping tcp", GW, 9001) != 8 {
        fail("tcp send");
    }
    let mut buf = [0u8; 64];
    let mut src = [0u8; 6];
    let n = recvfrom(fd, &mut buf, &mut src);
    if n == u64::MAX || n == 0 {
        fail("tcp recv");
    }
    expect(&buf[..n as usize], b"ping tcp");
    let _ = close(fd);
    puts("net: tcp ok\n");

    // UDP echo server: the host client sends through hostfwd, we answer
    let fd = socket(2, 9000);
    if fd == u64::MAX {
        fail("udp socket");
    }
    let mut aux = [0u8; 6];
    let n = recvfrom(fd, &mut buf, &mut aux);
    if n == u64::MAX || n == 0 {
        fail("udp recv");
    }
    let sip = u32::from_be_bytes([aux[0], aux[1], aux[2], aux[3]]);
    let sport = u16::from_be_bytes([aux[4], aux[5]]);
    if sendto(fd, &buf[..n as usize], sip, sport) != n {
        fail("udp send");
    }
    let _ = close(fd);
    puts("net: udp ok\n");
    puts("net: ok\n");
    exit(0)
}
