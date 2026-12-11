use std::env;

const SECTORS: usize = 12288;
const SB_LBA: u64 = 8192;
const FAT_LBA: u64 = 8193;
const FAT_SECTORS: u64 = 4;
const DATA_START: u64 = 8199;
const JOURNAL_LBA: u64 = 8197;

fn put(img: &mut [u8], lba: u64, off: u64, b: &[u8]) {
    let at = (lba * 512 + off) as usize;
    img[at..at + b.len()].copy_from_slice(b);
}

fn put32(img: &mut [u8], lba: u64, off: u64, v: u32) {
    put(img, lba, off, &v.to_le_bytes());
}

fn main() {
    let out = env::var("IMG_OUT").expect("IMG_OUT");
    let seed = env::var("IMG_SEED").expect("IMG_SEED");
    let mut img = vec![0u8; SECTORS * 512];
    put(&mut img, SB_LBA, 0, b"FCFSv3\0\0");
    put32(&mut img, SB_LBA, 8, 0);
    put32(&mut img, SB_LBA, 12, FAT_LBA as u32);
    put32(&mut img, SB_LBA, 16, FAT_SECTORS as u32);
    put32(&mut img, SB_LBA, 20, DATA_START as u32);
    put32(&mut img, SB_LBA, 24, JOURNAL_LBA as u32);
    put32(&mut img, FAT_LBA, 0, 0xFFFF_FFFF);
    put32(&mut img, FAT_LBA, 4, 0xFFFF_FFFF);
    put(&mut img, DATA_START, 0, b"FCFSDIR\0");
    put32(&mut img, DATA_START, 8, 1);
    let mut name = [0u8; 16];
    name[..5].copy_from_slice(b"notes");
    put(&mut img, DATA_START, 16, &name);
    img[(DATA_START * 512 + 32) as usize] = 0;
    put32(&mut img, DATA_START, 36, 1);
    put32(&mut img, DATA_START, 40, seed.len() as u32);
    put(&mut img, DATA_START + 1, 0, seed.as_bytes());
    let len = img.len();
    std::fs::write(&out, img).expect("write image");
    println!("mkdata: {} ({} bytes, seed {} bytes)", out, len, seed.len());
}
