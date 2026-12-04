#![no_std]
#![no_main]

use simplex_api::{cachestat, exit, info, putnum, puts, write};

const ART: &str = include_str!("../art.txt");

#[no_mangle]
pub extern "C" fn _start() -> ! {
    write(1, ART.as_bytes());
    let mut buf = [0u8; 256];
    let n = info(&mut buf) as usize;
    let n = n.min(buf.len());
    write(1, &buf[..n]);
    let mut cs = [0u8; 24];
    if cachestat(&mut cs) == 0 {
        let hits = u64::from_le_bytes(cs[0..8].try_into().unwrap_or([0; 8]));
        let misses = u64::from_le_bytes(cs[8..16].try_into().unwrap_or([0; 8]));
        let flushes = u64::from_le_bytes(cs[16..24].try_into().unwrap_or([0; 8]));
        puts("cache: ");
        putnum(hits);
        puts(" hits, ");
        putnum(misses);
        puts(" misses, ");
        putnum(flushes);
        puts(" flushes\n");
    }
    exit(0)
}
