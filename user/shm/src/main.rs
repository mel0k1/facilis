#![no_std]
#![no_main]

use vulgaris::{
    exit, fork, mmap_f, putnum, puts, sleep, wait, write_res, MAP_PRIVATE, MAP_SHARED, PROT_READ,
    PROT_WRITE,
};

fn eq(hay: &[u8], needle: &[u8]) -> bool {
    hay.len() == needle.len() && hay == needle
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let a = mmap_f(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED);
    if a == u64::MAX {
        puts("shm: fail mmap\n");
        exit(1)
    }
    let ap = a as *mut u8;
    unsafe { core::ptr::copy_nonoverlapping(b"shared".as_ptr(), ap, 6) };
    let b = mmap_f(0, 4096, PROT_READ | PROT_WRITE, MAP_PRIVATE);
    if b == u64::MAX {
        puts("shm: fail priv mmap\n");
        exit(1)
    }
    let bp = b as *mut u8;
    unsafe { core::ptr::copy_nonoverlapping(b"priv0".as_ptr(), bp, 5) };
    let child = fork();
    if child == 0 {
        sleep(150);
        let got = unsafe { core::slice::from_raw_parts(ap, 6) };
        if !eq(got, b"shared") {
            puts("shm: fail child read\n");
            exit(2)
        }
        puts("shm: child read ok\n");
        unsafe { core::ptr::copy_nonoverlapping(b"child!".as_ptr(), ap.add(64), 6) };
        unsafe { core::ptr::copy_nonoverlapping(b"cpriv".as_ptr(), bp, 5) };
        exit(0)
    }
    sleep(50);
    unsafe { core::ptr::copy_nonoverlapping(b"ppriv".as_ptr(), bp, 5) };
    let code = wait(child);
    if code != 0 {
        puts("shm: fail child code ");
        putnum(code);
        puts("\n");
        exit(1)
    }
    let got = unsafe { core::slice::from_raw_parts(ap.add(64), 6) };
    if !eq(got, b"child!") {
        puts("shm: fail shared writeback\n");
        exit(1)
    }
    puts("shm: shared ok\n");
    let got = unsafe { core::slice::from_raw_parts(bp, 5) };
    if !eq(got, b"ppriv") {
        puts("shm: fail private\n");
        exit(1)
    }
    puts("shm: private ok\n");
    puts("shm: ok\n");
    exit(0)
}
