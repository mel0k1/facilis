use std::env;
use std::fs;
use std::path::PathBuf;

const IMG_SIZE: u64 = 8 * 1024 * 1024;
const SB_LBA: u64 = 8192;
const SECTOR: u64 = 512;
const MOTD: &[u8] = b"welcome to facilis 0.4.0\n";

struct FileNode {
    name: [u8; 16],
    start: u64,
    size: u32,
    data: Vec<u8>,
}

fn name_bytes(name: &str) -> [u8; 16] {
    let mut nb = [0u8; 16];
    let len = name.len().min(16);
    nb[..len].copy_from_slice(&name.as_bytes()[..len]);
    nb
}

fn write_dir_block(img: &mut [u8], lba: u64, entries: &[([u8; 16], u8, u32, u32, u32)]) {
    assert!(entries.len() <= 12, "dir block overflow");
    let off = (lba * SECTOR) as usize;
    img[off..off + 7].copy_from_slice(b"FCFSDIR");
    img[off + 8..off + 12].copy_from_slice(&(entries.len() as u32).to_le_bytes());
    img[off + 12..off + 16].copy_from_slice(&0u32.to_le_bytes());
    for (i, (name, kind, start, size, child)) in entries.iter().enumerate() {
        let e = off + 16 + i * 40;
        img[e..e + 16].copy_from_slice(name);
        img[e + 16] = *kind;
        img[e + 20..e + 24].copy_from_slice(&start.to_le_bytes());
        img[e + 24..e + 28].copy_from_slice(&size.to_le_bytes());
        img[e + 28..e + 32].copy_from_slice(&child.to_le_bytes());
        img[e + 32..e + 36].copy_from_slice(&0u32.to_le_bytes());
    }
}

fn main() {
    println!(
        "cargo:rerun-if-changed={}",
        env::var_os("IMG_KERNEL").unwrap_or_default().to_string_lossy()
    );
    println!("cargo:rerun-if-env-changed=IMG_KERNEL_MTIME");
    println!(
        "cargo:rerun-if-changed={}",
        env::var_os("IMG_EMBED_DIR").unwrap_or_default().to_string_lossy()
    );
    let kernel = PathBuf::from(env::var_os("IMG_KERNEL").expect("IMG_KERNEL not set"));
    let out = PathBuf::from(env::var_os("IMG_OUT").expect("IMG_OUT not set"));
    bootloader::DiskImageBuilder::new(kernel)
        .create_bios_image(&out)
        .expect("failed to create bios image");

    let embed = PathBuf::from(env::var_os("IMG_EMBED_DIR").expect("IMG_EMBED_DIR not set"));
    let mut names: Vec<String> = fs::read_dir(&embed)
        .expect("embed dir missing")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n != "init")
        .collect();
    names.sort();

    let root_lba = SB_LBA + 1;
    let bin_lba = SB_LBA + 2;
    let etc_lba = SB_LBA + 3;
    let mut cursor = SB_LBA + 4;

    let mut bin_files = Vec::new();
    for name in &names {
        let data = fs::read(embed.join(name)).expect("read program");
        bin_files.push(FileNode {
            name: name_bytes(name),
            start: cursor,
            size: data.len() as u32,
            data,
        });
        cursor += (bin_files.last().unwrap().data.len() as u64 + SECTOR - 1) / SECTOR;
    }
    let motd = FileNode {
        name: name_bytes("motd"),
        start: cursor,
        size: MOTD.len() as u32,
        data: MOTD.to_vec(),
    };
    cursor += (MOTD.len() as u64 + SECTOR - 1) / SECTOR;

    let mut img = vec![0u8; IMG_SIZE.max(cursor) as usize];
    fs::read(&out).expect("read bios image").into_iter().enumerate().for_each(|(i, b)| img[i] = b);

    for f in bin_files.iter().chain(core::iter::once(&motd)) {
        let off = (f.start * SECTOR) as usize;
        img[off..off + f.data.len()].copy_from_slice(&f.data);
    }

    let bin_entries: Vec<([u8; 16], u8, u32, u32, u32)> = bin_files
        .iter()
        .map(|f| (f.name, 0u8, f.start as u32, f.size, 0u32))
        .collect();
    write_dir_block(&mut img, bin_lba, &bin_entries);
    write_dir_block(&mut img, etc_lba, &[(
        motd.name,
        0u8,
        motd.start as u32,
        motd.size,
        0u32,
    )]);
    write_dir_block(&mut img, root_lba, &[
        (name_bytes("bin"), 1u8, 0, 0, bin_lba as u32),
        (name_bytes("etc"), 1u8, 0, 0, etc_lba as u32),
    ]);

    let sb = (SB_LBA * SECTOR) as usize;
    img[sb..sb + 8].copy_from_slice(b"FCFSv2\0\0");
    img[sb + 8..sb + 12].copy_from_slice(&(root_lba as u32).to_le_bytes());

    fs::write(&out, &img).expect("write image");
    println!(
        "cargo:warning=fs: {} files in bin/, 1 in etc/, image {} bytes",
        bin_files.len(),
        IMG_SIZE.max(cursor)
    );
}
