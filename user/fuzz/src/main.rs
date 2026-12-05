#![no_std]
#![no_main]

use simplex_api::{exit, putnum, puts, raw6};

const ROUNDS: u64 = 6;
const ARGS_PER_NUM: u64 = 3;

const PATTERNS: [u64; 8] = [
    4,
    1,
    2,
    3,
    u64::MAX,
    0xdead_0000_0000,
    0x400_000,
    0x2000_0000_0040,
];

const NUMS: [u64; 42] = [
    2, 8, 12, 17, 18, 19, 20, 22, 24, 32, 39,
    82, 83, 84, 86, 87, 186, 228, 257,
    4096, 4097, 4098, 4100, 4101, 4103, 4104, 4105, 4106, 4107, 4108, 4110,
    4111, 4113, 4114, 4115, 4116, 4118, 4119, 4120, 4121, 4122, 4123,
];

#[no_mangle]
pub extern "C" fn _start(_argc: u64, _argv: *const *const u8, _envp: *const *const u8) -> ! {
    let mut iov: [u64; 8] = [
        0xdead_0000_0000,
        100,
        0,
        0,
        0x400_000,
        16,
        PATTERNS[7],
        8,
    ];
    let mut junk = [0x7f_u8; 16];
    iov[6] = junk.as_ptr() as u64;
    let mut syscalls = 0u64;
    let mut round = 1;
    while round <= ROUNDS {
        let mut i = 0;
        while i < NUMS.len() as u64 {
            let num = NUMS[i as usize];
            let mut k = 0;
            while k < ARGS_PER_NUM {
                let base = round * 7 + k * 5 + i * 3;
                let a1 = PATTERNS[(base % 8) as usize];
                let a2 = PATTERNS[((base * 3 + 1) % 8) as usize];
                let a3 = PATTERNS[((base * 5 + 2) % 8) as usize];
                let a4 = PATTERNS[((base * 7 + 3) % 8) as usize];
                let _ = raw6(num, a1, a2, a3, a4, 0, 0);
                syscalls += 1;
                k += 1;
            }
            i += 1;
        }
        let _ = raw6(19, 1, iov.as_ptr() as u64, 4, 0, 0, 0);
        let _ = raw6(20, 1, iov.as_ptr() as u64, 4, 0, 0, 0);
        syscalls += 2;
        junk[0] = round as u8;
        puts("fuzz: round ");
        putnum(round);
        puts(" ok\n");
        round += 1;
    }
    puts("fuzz: rounds=");
    putnum(ROUNDS);
    puts(" syscalls=");
    putnum(syscalls);
    puts(" ok\n");
    exit(0)
}
