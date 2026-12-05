#![no_std]
#![no_main]

use simplex_api::{args, exit, num_str, parse_u64, write_res};

#[no_mangle]
pub extern "C" fn _start(argc: u64, argv: *const *const u8, _envp: *const *const u8) -> ! {
    let a = args(argc, argv);
    let n = a.get(1).map(|s| parse_u64(s)).unwrap_or(0);
    for i in 1..=n {
        let mut b = [0u8; 20];
        let len = num_str(i, &mut b);
        write_res(1, &b[20 - len..]);
        write_res(1, b"\n");
    }
    exit(0)
}
