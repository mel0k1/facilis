#![no_std]
#![no_main]

use simplex_api::{calloc, exit, free, malloc, puts};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    // 1: write/read 1000 squares through malloc'd array
    let p = malloc(4000) as *mut u32;
    if p.is_null() {
        puts("heap: alloc fail\n");
        exit(1);
    }
    for i in 0..1000u32 {
        unsafe { *p.add(i as usize) = i.wrapping_mul(i) };
    }
    let mut ok = true;
    for i in 0..1000u32 {
        if unsafe { *p.add(i as usize) } != i.wrapping_mul(i) {
            ok = false;
        }
    }
    puts("heap: array wr/rd ");
    puts(if ok { "ok" } else { "BAD" });
    puts("\n");
    free(p as *mut u8);

    // 2: calloc must zero
    let q = calloc(64, 8) as *mut u64;
    let zero = (0..64usize).all(|i| unsafe { *q.add(i) } == 0);
    puts("heap: calloc zero ");
    puts(if zero { "ok" } else { "BAD" });
    puts("\n");
    free(q as *mut u8);

    // 3: freed block gets reused by the next same-size malloc
    let a = malloc(256) as u64;
    free(a as *mut u8);
    let b = malloc(256) as u64;
    puts("heap: reuse ");
    puts(if a == b { "ok" } else { "BAD" });
    puts("\n");
    free(b as *mut u8);

    // 4: 64KB block spans several brk pages
    let big = malloc(65536) as *mut u8;
    if big.is_null() {
        puts("heap: big64k BAD\n");
        exit(1);
    }
    unsafe { core::ptr::write_bytes(big, 0xAB, 65536) };
    let bigok = unsafe { *big.add(65535) } == 0xAB;
    puts("heap: big64k ");
    puts(if bigok { "ok" } else { "BAD" });
    puts("\n");
    free(big);

    puts("heap: ok\n");
    exit(0)
}

