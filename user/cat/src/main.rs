#![no_std]
#![no_main]

use simplex_api::{args, exit, puts, readfile, write};

#[no_mangle]
pub extern "C" fn _start(argc: u64, argv: *const *const u8, _envp: *const *const u8) -> ! {
    let args = args(argc, argv);
    let path: &[u8] = match args.get(1) {
        Some(p) => p,
        None => b"etc/motd",
    };
    let mut buf = [0u8; 1024];
    let n = readfile(path, &mut buf);
    if n == u64::MAX {
        puts("cat: no such file\n");
        exit(1)
    }
    write(1, &buf[..n as usize]);
    exit(0)
}
