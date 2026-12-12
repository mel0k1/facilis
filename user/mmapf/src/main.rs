#![no_std]
#![no_main]

use vulgaris::{
    close, exit, mmap_file, mmap_file_flags, msync, munmap, open, pread, puts, unlink, write_res,
    MAP_SHARED, MODE_RDWR, MODE_WRONLY, O_CREAT, PROT_READ, PROT_WRITE,
};

fn fail(stage: &str) -> ! {
    puts("mmapf: fail ");
    puts(stage);
    puts("\n");
    exit(1)
}

fn pattern(i: usize) -> u8 {
    b'A' + ((i / 64) % 26) as u8
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut data = [0u8; 8192];
    for i in 0..8192 {
        data[i] = pattern(i);
    }
    let fd = open(b"mmdata", MODE_WRONLY | O_CREAT);
    if fd == u64::MAX {
        fail("create");
    }
    if write_res(fd, &data) != 8192 {
        fail("write");
    }
    let _ = close(fd);

    let fd = open(b"mmdata", MODE_RDWR);
    if fd == u64::MAX {
        fail("open");
    }
    let a = mmap_file(0, 8192, PROT_READ | PROT_WRITE, fd, 0);
    if a == u64::MAX {
        fail("mmap");
    }
    let ap = a as *mut u8;
    let mut ok = true;
    for i in 0..8192 {
        let got = unsafe { *ap.add(i) };
        if got != pattern(i) {
            ok = false;
            break;
        }
    }
    if !ok {
        fail("content");
    }
    puts("mmapf: map ok\n");

    unsafe { *ap = b'X' };
    let mut back = [0u8; 16];
    let n = pread(fd, &mut back, 0);
    if n != 16 || back[0] != b'A' {
        fail("private");
    }
    puts("mmapf: private ok\n");

    let b = mmap_file(0, 4096, PROT_READ | PROT_WRITE, fd, 4096);
    if b == u64::MAX {
        fail("mmap off");
    }
    let bp = b as *mut u8;
    let mut ok = true;
    for i in 0..4096 {
        let got = unsafe { *bp.add(i) };
        if got != pattern(4096 + i) {
            ok = false;
            break;
        }
    }
    if !ok {
        fail("off content");
    }
    puts("mmapf: off ok\n");

    let c = mmap_file_flags(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if c == u64::MAX {
        fail("mmap shared");
    }
    let cp = c as *mut u8;
    let tag = *b"SHARED-42";
    for i in 0..tag.len() {
        unsafe { *cp.add(i) = tag[i] };
    }
    if munmap(c, 4096) != 0 {
        fail("shared munmap");
    }
    let mut back = [0u8; 9];
    if pread(fd, &mut back, 0) != 9 || back != tag {
        fail("shared");
    }
    puts("mmapf: shared ok\n");

    let d = mmap_file_flags(0, 4096, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 4096);
    if d == u64::MAX {
        fail("mmap msync");
    }
    let tag2 = *b"SYNCED-7";
    for i in 0..tag2.len() {
        unsafe { *(d as *mut u8).add(i) = tag2[i] };
    }
    if msync(d, 4096, 0) != 0 {
        fail("msync");
    }
    let mut back2 = [0u8; 8];
    if pread(fd, &mut back2, 4096) != 8 || back2 != tag2 {
        fail("msync data");
    }
    let _ = munmap(d, 4096);
    puts("mmapf: msync ok\n");

    let _ = munmap(a, 8192);
    let _ = munmap(b, 4096);
    let _ = close(fd);
    let _ = unlink(b"mmdata");
    puts("mmapf: ok\n");
    exit(0)
}
