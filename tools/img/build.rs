use std::env;
use std::fs;
use std::path::PathBuf;

const IMG_SIZE: u64 = 8 * 1024 * 1024;
const PAYLOAD_LBA: u64 = 8192;
const SECTOR: u64 = 512;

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

    let table_start = PAYLOAD_LBA * SECTOR;
    let mut cursor = table_start + 8 + 4 + (names.len() as u64) * 28;
    cursor = (cursor + SECTOR - 1) / SECTOR * SECTOR;

    let mut entries = Vec::new();
    let mut files = Vec::new();
    for name in &names {
        let data = fs::read(embed.join(name)).expect("read program");
        let mut nb = [0u8; 16];
        let nb_len = name.len().min(16);
        nb[..nb_len].copy_from_slice(&name.as_bytes()[..nb_len]);
        entries.push((nb, cursor / SECTOR, data.len() as u32));
        cursor = (cursor + data.len() as u64 + SECTOR - 1) / SECTOR * SECTOR;
        files.push(data);
    }

    let mut img = vec![0u8; IMG_SIZE.max(cursor) as usize];
    fs::read(&out).expect("read bios image").into_iter().enumerate().for_each(|(i, b)| img[i] = b);

    img[table_start as usize..table_start as usize + 8].copy_from_slice(b"FCLSPL01");
    img[table_start as usize + 8..table_start as usize + 12]
        .copy_from_slice(&(names.len() as u32).to_le_bytes());
    for (i, (nb, lba, size)) in entries.iter().enumerate() {
        let off = table_start as usize + 12 + i * 28;
        img[off..off + 16].copy_from_slice(nb);
        img[off + 16..off + 20].copy_from_slice(&(*lba as u32).to_le_bytes());
        img[off + 20..off + 24].copy_from_slice(&size.to_le_bytes());
    }
    let mut write_at = table_start + 12 + (names.len() as u64) * 28;
    write_at = (write_at + SECTOR - 1) / SECTOR * SECTOR;
    for data in &files {
        let off = write_at as usize;
        img[off..off + data.len()].copy_from_slice(data);
        write_at += data.len() as u64;
        write_at = (write_at + SECTOR - 1) / SECTOR * SECTOR;
    }
    fs::write(&out, &img).expect("write image");
    println!("cargo:warning=payload: {} programs at lba {}", names.len(), PAYLOAD_LBA);
}
