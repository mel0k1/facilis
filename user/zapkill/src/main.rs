#![no_std]
#![no_main]

use simplex_api::{exit, puts, unlink};

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    // unlink succeeds even though zap still holds the file open
    if unlink(b"tmp/zdata") == 0 {
        puts("zapkill: unlinked\n");
        exit(0)
    }
    puts("zapkill: unlink failed\n");
    exit(1)
}
