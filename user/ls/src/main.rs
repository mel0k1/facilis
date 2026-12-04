#![no_std]
#![no_main]

use simplex_api::{args, exit, list, puts, Iter, KIND_DIR};

#[no_mangle]
pub extern "C" fn _start(argc: u64, argv: *const *const u8, _envp: *const *const u8) -> ! {
    let args = args(argc, argv);
    let mut buf = [0u8; 512];
    match args.get(1) {
        Some(p) => {
            puts("ls: listing\n");
            let n = list(p, &mut buf);
            if n == u64::MAX {
                puts("ls: no such dir\n");
                exit(1)
            }
            puts("ls: got entries\n");
            for e in Iter::new(&buf, n as usize) {
                puts("  ");
                puts(e.name());
                puts("\n");
            }
            puts("ls: done\n");
        }
        None => {
            let n = list(b"/", &mut buf);
            if n == u64::MAX || n == 0 {
                puts("ls: root fail\n");
                exit(1)
            }
            for e in Iter::new(&buf, n as usize) {
                if e.kind == KIND_DIR {
                    puts(e.name());
                    puts(":\n");
                    let mut sub = [0u8; 512];
                    let m = list(e.name_bytes(), &mut sub);
                    if m != u64::MAX {
                        for f in Iter::new(&sub, m as usize) {
                            puts("  ");
                            puts(f.name());
                            puts("\n");
                        }
                    }
                } else {
                    puts("  ");
                    puts(e.name());
                    puts("\n");
                }
            }
        }
    }
    exit(0)
}
