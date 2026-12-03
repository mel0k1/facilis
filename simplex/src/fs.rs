use alloc::vec::Vec;
use spin::Mutex;

use crate::frame::ata;
use crate::log;

const SB_LBA: u64 = 8192;
const SB_MAGIC: &[u8; 8] = b"FCFSv2\0\0";
const DIR_MAGIC: &[u8; 7] = b"FCFSDIR";
const KIND_FILE: u8 = 0;
const KIND_DIR: u8 = 1;
const MAX_DEPTH: usize = 8;

struct Node {
    name: [u8; 16],
    kind: u8,
    start: u64,
    size: u64,
    children: Vec<usize>,
}

static TREE: Mutex<Vec<Node>> = Mutex::new(Vec::new());

fn le32(b: &[u8]) -> u64 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64
}

fn read_dir_block(lba: u64, out: &mut Vec<([u8; 16], u8, u64, u64, u64)>, chain: &mut usize) -> bool {
    if lba == 0 || *chain > 64 {
        return false;
    }
    *chain += 1;
    let mut sector = [0u8; 512];
    if !ata::read_sectors(lba, 1, &mut sector) {
        return false;
    }
    if &sector[0..7] != DIR_MAGIC {
        return false;
    }
    let count = le32(&sector[8..12]).min(12) as usize;
    for i in 0..count {
        let off = 16 + i * 40;
        let mut name = [0u8; 16];
        name.copy_from_slice(&sector[off..off + 16]);
        let kind = sector[off + 16];
        let start = le32(&sector[off + 20..off + 24]);
        let size = le32(&sector[off + 24..off + 28]);
        let child = le32(&sector[off + 28..off + 32]);
        out.push((name, kind, start, size, child));
    }
    let next = le32(&sector[12..16]);
    if next != 0 {
        return read_dir_block(next, out, chain);
    }
    true
}

fn add_dir(lba: u64, name: [u8; 16], depth: usize, stats: &mut (u32, u32)) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let mut entries = Vec::new();
    let mut chain = 0;
    if !read_dir_block(lba, &mut entries, &mut chain) {
        return false;
    }
    let idx = TREE.lock().len();
    {
        let mut tree = TREE.lock();
        tree.push(Node {
            name,
            kind: KIND_DIR,
            start: 0,
            size: 0,
            children: Vec::new(),
        });
    }
    stats.0 += 1;
    for (name, kind, start, size, child) in entries {
        match kind {
            KIND_FILE => {
                let mut tree = TREE.lock();
                tree.push(Node {
                    name,
                    kind: KIND_FILE,
                    start,
                    size,
                    children: Vec::new(),
                });
                let new_idx = tree.len() - 1;
                tree[idx].children.push(new_idx);
                stats.1 += 1;
            }
            KIND_DIR => {
                if child == 0 {
                    return false;
                }
                let child_idx = TREE.lock().len();
                if !add_dir(child, name, depth + 1, stats) {
                    return false;
                }
                let mut tree = TREE.lock();
                tree[idx].children.push(child_idx);
            }
            _ => return false,
        }
    }
    true
}

pub fn init() -> bool {
    let mut sector = [0u8; 512];
    if !ata::read_sectors(SB_LBA, 1, &mut sector) {
        log!("fs: superblock read failed");
        return false;
    }
    if &sector[0..8] != SB_MAGIC {
        log!("fs: bad superblock magic");
        return false;
    }
    let root_lba = le32(&sector[8..12]);
    if root_lba == 0 {
        log!("fs: empty root");
        return false;
    }
    let mut stats = (0u32, 0u32);
    let root_name = [0u8; 16];
    if !add_dir(root_lba, root_name, 1, &mut stats) {
        log!("fs: tree parse failed");
        return false;
    }
    stats.0 -= 1;
    log!("fs: {} dirs, {} files", stats.0, stats.1);
    true
}

fn resolve_dir(path: &[u8]) -> Option<usize> {
    let tree_len = TREE.lock().len();
    if tree_len == 0 {
        return None;
    }
    let mut cur = 0usize;
    for part in path.split(|&b| b == b'/') {
        if part.is_empty() {
            continue;
        }
        let children = {
            let tree = TREE.lock();
            tree[cur].children.clone()
        };
        let next = children.into_iter().find(|&c| {
            let tree = TREE.lock();
            let n = &tree[c];
            let end = n.name.iter().position(|&b| b == 0).unwrap_or(16);
            &n.name[..end] == part && n.kind == KIND_DIR
        });
        cur = next?;
    }
    Some(cur)
}

fn find_file(dir: usize, name: &[u8]) -> Option<(u64, u64)> {
    let children = {
        let tree = TREE.lock();
        tree[dir].children.clone()
    };
    for c in children {
        let found = {
            let tree = TREE.lock();
            let n = &tree[c];
            let end = n.name.iter().position(|&b| b == 0).unwrap_or(16);
            &n.name[..end] == name && n.kind == KIND_FILE
        };
        if found {
            let tree = TREE.lock();
            let n = &tree[c];
            return Some((n.start, n.size));
        }
    }
    None
}

fn read_file(start: u64, size: u64) -> Option<Vec<u8>> {
    if size == 0 || size > 1 << 20 {
        return None;
    }
    let sectors = ((size + 511) / 512) as u32;
    let mut data = alloc::vec![0u8; sectors as usize * 512];
    if !ata::read_sectors(start, sectors, &mut data) {
        return None;
    }
    data.truncate(size as usize);
    Some(data)
}

pub fn load(name: &[u8]) -> Option<Vec<u8>> {
    let tree = TREE.lock();
    let tree_len = tree.len();
    drop(tree);
    if tree_len == 0 {
        return None;
    }
    let dir = resolve_dir(b"bin")?;
    let (start, size) = find_file(dir, name)?;
    read_file(start, size)
}

pub fn list(path: &[u8]) -> Option<Vec<(u8, [u8; 16])>> {
    let tree = TREE.lock();
    let tree_len = tree.len();
    drop(tree);
    if tree_len == 0 {
        return None;
    }
    let node = resolve_dir(path)?;
    let children = {
        let tree = TREE.lock();
        tree[node].children.clone()
    };
    let mut out = Vec::new();
    for c in children {
        let tree = TREE.lock();
        let n = &tree[c];
        out.push((n.kind, n.name));
    }
    Some(out)
}

pub fn readfile(path: &[u8]) -> Option<Vec<u8>> {
    let tree = TREE.lock();
    let tree_len = tree.len();
    drop(tree);
    if tree_len == 0 {
        return None;
    }
    let (dir_path, name) = match path.iter().rposition(|&b| b == b'/') {
        Some(p) => (&path[..p], &path[p + 1..]),
        None => (&path[..], path),
    };
    let dir = resolve_dir(dir_path)?;
    let (start, size) = find_file(dir, name)?;
    read_file(start, size)
}
