use alloc::vec::Vec;
use spin::Mutex;

use crate::frame::ata;
use crate::log;

const PAYLOAD_LBA: u64 = 8192;
const MAGIC: &[u8; 8] = b"FCLSPL01";

struct Entry {
    name: [u8; 16],
    lba: u64,
    size: u64,
}

static TABLE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

pub fn init() {
    let mut sector = [0u8; 512];
    if !ata::read_sectors(PAYLOAD_LBA, 1, &mut sector) {
        log!("disk: payload table read failed");
        return;
    }
    if &sector[0..8] != MAGIC {
        log!("disk: bad payload magic");
        return;
    }
    let count = u32::from_le_bytes([sector[8], sector[9], sector[10], sector[11]]) as usize;
    let mut table = TABLE.lock();
    for i in 0..count {
        let off = 12 + i * 28;
        if off + 28 > 512 {
            break;
        }
        let name = {
            let mut n = [0u8; 16];
            n.copy_from_slice(&sector[off..off + 16]);
            n
        };
        let lba = u32::from_le_bytes([
            sector[off + 16],
            sector[off + 17],
            sector[off + 18],
            sector[off + 19],
        ]) as u64;
        let size = u32::from_le_bytes([
            sector[off + 20],
            sector[off + 21],
            sector[off + 22],
            sector[off + 23],
        ]) as u64;
        table.push(Entry { name, lba, size });
    }
    log!("disk: {} programs", table.len());
}

pub fn count() -> usize {
    TABLE.lock().len()
}

pub fn load(name: &[u8]) -> Option<Vec<u8>> {
    let entry = {
        let table = TABLE.lock();
        table
            .iter()
            .find(|e| trim(&e.name) == name)
            .map(|e| (e.lba, e.size))
    };
    let (lba, size) = entry?;
    let sectors = ((size + 511) / 512) as u32;
    let mut data = alloc::vec![0u8; sectors as usize * 512];
    if !ata::read_sectors(lba, sectors, &mut data) {
        return None;
    }
    data.truncate(size as usize);
    Some(data)
}

fn trim(name: &[u8; 16]) -> &[u8] {
    let end = name.iter().position(|&b| b == 0).unwrap_or(16);
    &name[..end]
}
