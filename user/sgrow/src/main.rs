#![no_std]
#![no_main]

use vulgaris::{exit, puts};
use core::hint::black_box;

const TOP: u64 = 0x7000_0000_0000;

fn fail(stage: &str) -> ! {
    puts("sgrow: fail ");
    puts(stage);
    puts("\n");
    exit(1)
}

// probe бьёт ниже смаппенных 16 страниц стека: каждый фолт растит стек на страницу
fn probe(i: u64) -> u8 {
    unsafe {
        let p = (TOP - (16 + i) * 4096) as *mut u8;
        core::ptr::write_volatile(p, i as u8);
        core::ptr::read_volatile(p)
    }
}

// глубокая рекурсия расходует стек далеко за 16 страниц
fn deep(n: u64, acc: u64) -> u64 {
    let b = [7u8; 64];
    black_box(&b);
    if n == 0 {
        acc
    } else {
        deep(n - 1, acc ^ b[0] as u64 ^ (acc << 1)) + b[1] as u64
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    for i in 1..=100u64 {
        if probe(i) != i as u8 {
            fail("probe")
        }
    }
    puts("sgrow: probe ok\n");

    let _ = deep(4000, 0);
    puts("sgrow: deep ok\n");

    puts("sgrow: ok\n");
    exit(0)
}
