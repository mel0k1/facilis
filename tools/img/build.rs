use std::env;
use std::fs;
use std::path::PathBuf;

const IMG_SIZE: u64 = 8 * 1024 * 1024;
const SB_LBA: u64 = 8192;
const FAT_LBA: u64 = 8193;
const FAT_SECTORS: u64 = 64;
const FAT_ENTRIES: u64 = FAT_SECTORS * 128;
const JOURNAL_LBA: u64 = FAT_LBA + FAT_SECTORS;
const DATA_START: u64 = JOURNAL_LBA + 2;
const SECTOR: u64 = 512;
const EOC: u32 = 0xFFFF_FFFF;
const MOTD: &[u8] = b"welcome to facilis 0.33.18\n";

struct FileNode {
    name: [u8; 16],
    start: u32,
    size: u32,
    data: Vec<u8>,
}

fn name_bytes(name: &str) -> [u8; 16] {
    let mut nb = [0u8; 16];
    let len = name.len().min(16);
    nb[..len].copy_from_slice(&name.as_bytes()[..len]);
    nb
}

fn write_dir_cluster(img: &mut [u8], c: u32, entries: &[([u8; 16], u8, u32, u32)]) {
    assert!(entries.len() <= 17, "dir cluster overflow");
    let off = ((DATA_START + c as u64) * SECTOR) as usize;
    img[off..off + 8].copy_from_slice(b"FCFSDIR\0");
    img[off + 8..off + 12].copy_from_slice(&(entries.len() as u32).to_le_bytes());
    img[off + 12..off + 16].copy_from_slice(&0u32.to_le_bytes());
    for (i, (name, kind, start, size)) in entries.iter().enumerate() {        let e = off + 16 + i * 28;
        img[e..e + 16].copy_from_slice(name);
        img[e + 16] = *kind;
        img[e + 20..e + 24].copy_from_slice(&start.to_le_bytes());
        img[e + 24..e + 28].copy_from_slice(&size.to_le_bytes());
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
    bootloader::DiskImageBuilder::new(kernel.clone())
        .create_bios_image(&out)
        .expect("failed to create bios image");
    let bios = fs::read(&out).expect("read bios image");
    fs::write(&out, patch_fs(bios)).expect("write image");
    if let Some(uefi_out) = env::var_os("IMG_UEFI_OUT") {
        let uefi_out = PathBuf::from(uefi_out);
        bootloader::DiskImageBuilder::new(kernel)
            .create_uefi_image(&uefi_out)
            .expect("failed to create uefi image");
        let uefi = fs::read(&uefi_out).expect("read uefi image");
        fs::write(&uefi_out, patch_fs(uefi)).expect("write uefi image");
    }
}

// lay the FCFSv3 filesystem over a bootloader disk image. the FS lives at
// LBA 8192 (byte 4MiB), which must stay clear of the bootloader payload -
// the kernel is stripped before imaging for exactly this reason
fn patch_fs(base: Vec<u8>) -> Vec<u8> {
    let embed = PathBuf::from(env::var_os("IMG_EMBED_DIR").expect("IMG_EMBED_DIR not set"));
    let mut names: Vec<String> = fs::read_dir(&embed)
        .expect("embed dir missing")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n != "init")
        .collect();
    names.sort();

    let mut fat = vec![0u32; FAT_ENTRIES as usize];
    let mut cursor: u32 = 0;
    fn alloc_clusters(fat: &mut Vec<u32>, cursor: &mut u32, n: usize) -> u32 {
        let start = *cursor;
        for i in 0..n {
            let c = start + i as u32;
            fat[c as usize] = if i == n - 1 { EOC } else { c + 1 };
        }
        *cursor += n as u32;
        start
    }

    let mut bin_files = Vec::new();
    for name in &names {
        let data = fs::read(embed.join(name)).expect("read program");
        let n = ((data.len() as u64 + SECTOR - 1) / SECTOR) as usize;
        let start = alloc_clusters(&mut fat, &mut cursor, n);
        bin_files.push(FileNode {
            name: name_bytes(name),
            start,
            size: data.len() as u32,
            data,
        });
    }
    let motd = FileNode {
        name: name_bytes("motd"),
        start: alloc_clusters(&mut fat, &mut cursor, 1),
        size: MOTD.len() as u32,
        data: MOTD.to_vec(),
    };
    let root_c = alloc_clusters(&mut fat, &mut cursor, 1);

    let bin_chunks = (bin_files.len() + 16) / 17;
    let bin_c = alloc_clusters(&mut fat, &mut cursor, bin_chunks);
    let etc_c = alloc_clusters(&mut fat, &mut cursor, 1);

    let mut img = vec![0u8; IMG_SIZE
        .max((DATA_START + cursor as u64) * SECTOR)
        .max(base.len() as u64) as usize];
    base.into_iter().enumerate().for_each(|(i, b)| img[i] = b);

    for f in bin_files.iter().chain(core::iter::once(&motd)) {
        let off = ((DATA_START + f.start as u64) * SECTOR) as usize;
        img[off..off + f.data.len()].copy_from_slice(&f.data);
    }

    let bin_entries: Vec<([u8; 16], u8, u32, u32)> = bin_files
        .iter()
        .map(|f| (f.name, 0u8, f.start, f.size))
        .collect();
    for (i, chunk) in bin_entries.chunks(17).enumerate() {
        write_dir_cluster(&mut img, bin_c + i as u32, chunk);
    }
    write_dir_cluster(&mut img, etc_c, &[(motd.name, 0u8, motd.start, motd.size)]);
    write_dir_cluster(&mut img, root_c, &[
        (name_bytes("bin"), 1u8, bin_c, 0),
        (name_bytes("etc"), 1u8, etc_c, 0),
    ]);

    for s in 0..FAT_SECTORS {
        let off = ((FAT_LBA + s) * SECTOR) as usize;
        for i in 0..128usize {
            let idx = (s as usize) * 128 + i;
            let v = fat.get(idx).copied().unwrap_or(0);
            img[off + i * 4..off + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
    }

    let sb = (SB_LBA * SECTOR) as usize;
    img[sb..sb + 8].copy_from_slice(b"FCFSv3\0\0");
    img[sb + 8..sb + 12].copy_from_slice(&root_c.to_le_bytes());
    img[sb + 12..sb + 16].copy_from_slice(&(FAT_LBA as u32).to_le_bytes());
    img[sb + 16..sb + 20].copy_from_slice(&(FAT_SECTORS as u32).to_le_bytes());
    img[sb + 20..sb + 24].copy_from_slice(&(DATA_START as u32).to_le_bytes());
    img[sb + 24..sb + 28].copy_from_slice(&(JOURNAL_LBA as u32).to_le_bytes());

    println!(
        "cargo:warning=fs: {} files in bin/, {} clusters used",
        bin_files.len(),
        cursor
    );
    img
}
