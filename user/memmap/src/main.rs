#![no_std]
#![no_main]

use vulgaris::{exit, fork, framestat, mmap, mprotect, munmap, puts, putnum, wait, PROT_READ, PROT_WRITE};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let a = mmap(0, 8192, PROT_READ | PROT_WRITE);
    if a == u64::MAX {
        puts("memmap: fail mmap\n");
        exit(1)
    }
    puts("memmap: base ok\n");
    let p = a as *mut u8;
    unsafe { core::ptr::copy_nonoverlapping(b"mmap bytes".as_ptr(), p, 10) };
    let got = unsafe { core::slice::from_raw_parts(p, 10) };
    if got != b"mmap bytes" {
        puts("memmap: fail rw\n");
        exit(1)
    }
    puts("memmap: rw ok\n");
    if mprotect(a, 4096, PROT_READ) != 0 {
        puts("memmap: fail mprotect\n");
        exit(1)
    }
    let child = fork();
    if child == 0 {
        unsafe { *p = 1 };
        puts("memmap: child wrote\n");
        exit(0)
    }
    let code = wait(child);
    puts("memmap: child ro code ");
    putnum(code);
    puts("\n");
    if munmap(a, 8192) != 0 {
        puts("memmap: fail munmap\n");
        exit(1)
    }
    puts("memmap: munmap ok\n");
    let b = mmap(0, 4096, PROT_READ | PROT_WRITE);
    if b == u64::MAX {
        puts("memmap: fail remap\n");
        exit(1)
    }
    let _ = munmap(b, 4096);
    let (t0, f0) = framestat();
    let big = mmap(0, 4 * 1024 * 1024, PROT_READ | PROT_WRITE);
    if big == u64::MAX {
        puts("memmap: fail big mmap\n");
        exit(1)
    }
    let (t1, f1) = framestat();
    if t1 != t0 || f1 != f0 {
        puts("memmap: fail lazy\n");
        exit(1)
    }
    let bp = big as *mut u8;
    unsafe { *bp = 7 };
    if unsafe { *bp } != 7 {
        puts("memmap: fail lazy rw\n");
        exit(1)
    }
    let (t2, f2) = framestat();
    if t2 != t0 || f2 + 1 != f0 {
        puts("memmap: fail lazy2\n");
        exit(1)
    }
    if munmap(big, 4 * 1024 * 1024) != 0 {
        puts("memmap: fail lazy munmap\n");
        exit(1)
    }
    let (t3, f3) = framestat();
    if t3 != t0 || f3 != f0 {
        puts("memmap: fail lazy free\n");
        exit(1)
    }
    puts("memmap: lazy ok\n");
    puts("memmap: ok\n");
    exit(0)
}
