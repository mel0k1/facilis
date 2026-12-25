#![no_std]
#![no_main]

use vulgaris::{args, exit, puts, write};

// exec target: prints argv after argv[0], proving argv transfer through exec
#[no_mangle]
pub extern "C" fn _start(argc: u64, argv: *const *const u8, _envp: *const *const u8) -> ! {
    let a = args(argc, argv);
    puts("echoargs:");
    for s in a.iter().skip(1) {
        puts(" ");
        write(1, s);
    }
    puts("\n");
    exit(0)
}
