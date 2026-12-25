use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use spin::Mutex;

use crate::dev::ata;
use crate::log;

const SB_LBA: u64 = 8192;
const SB_MAGIC: &[u8; 8] = b"FCFSv3\0\0";
const DIR_MAGIC: &[u8; 8] = b"FCFSDIR\0";
pub const KIND_FILE: u8 = 0;
const KIND_DIR: u8 = 1;
const KIND_DEAD: u8 = 2;
// pseudo device id for heap-backed ram volumes (never collides with ata)
const RAM_DEV: u8 = 0xF0;
pub const KIND_PSEUDO: u8 = 3;
pub const KIND_FIFO: u8 = 4;
const TOMBSTONE: u8 = 0xFF;
const EOC: u32 = 0xFFFF_FFFF;
const ENTRIES_PER_SECTOR: usize = 128;
const DIR_ENTRIES_PER_CLUSTER: usize = 17;
const MAX_DEPTH: usize = 8;
const CACHE_SLOTS: usize = 128;

pub const MODE_RDONLY: u64 = 0;
pub const MODE_WRONLY: u64 = 1;
pub const O_CREAT: u64 = 0x40;
pub const R_READ: u8 = 1;
pub const R_WRITE: u8 = 2;

struct Node {
    name: [u8; 16],
    kind: u8,
    sb: u16,
    start: u32,
    size: u64,
    parent: usize,
    children: Vec<usize>,
    freed: bool,
    pseudo: u32,
    mounted: bool,
}

// one superblock per mounted volume instance: the driver object plus the
// tree node that roots this volume. sb id = index; nodes carry their sb.
struct Superblock {
    volume: spin::Mutex<Box<dyn Volume>>,
    root_node: usize,
}

static SUPERBLOCKS: Mutex<Vec<Superblock>> = Mutex::new(Vec::new());

// run f against a superblock's volume driver; the superblock lock is held
// for the duration, no TREE locks may be taken inside f.
fn with_volume<R>(sb: u16, f: impl FnOnce(&mut dyn Volume) -> R) -> R {
    let mut sbs = SUPERBLOCKS.lock();
    let s = sbs.get_mut(sb as usize).expect("fs: bad sb");
    let mut v = s.volume.lock();
    f(&mut **v)
}

fn sb_dev(sb: u16) -> u8 {
    with_volume(sb, |v| v.dev())
}

static TREE: Mutex<Vec<Node>> = Mutex::new(Vec::new());

pub trait PseudoFile: Send {
    fn generate(&self) -> Vec<u8>;
    fn writable(&self) -> bool {
        false
    }
    fn accept(&self, _data: &[u8]) {}
}

struct Uptime;
impl PseudoFile for Uptime {
    fn generate(&self) -> Vec<u8> {
        alloc::format!("{} ms
", crate::dev::legacy::uptime_ms()).into_bytes()
    }
}

struct Meminfo;
impl PseudoFile for Meminfo {
    fn generate(&self) -> Vec<u8> {
        let (total, free) = crate::frame::mem::frame_stats();
        alloc::format!("frames total {} free {}
", total, free).into_bytes()
    }
}

struct Version;
impl PseudoFile for Version {
    fn generate(&self) -> Vec<u8> {
        alloc::format!("facilis {}
", crate::syscall::VERSION).into_bytes()
    }
}

struct Tasks;
impl PseudoFile for Tasks {
    fn generate(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (id, st) in crate::proc::task_list() {
            out.extend_from_slice(alloc::format!("pid {} {}
", id, st).as_bytes());
        }
        out
    }
}

struct Dentry;
impl PseudoFile for Dentry {
    fn generate(&self) -> Vec<u8> {
        let (h, m, n) = dentry_stats();
        alloc::format!("dentry hits {} misses {} live {}
", h, m, n).into_bytes()
    }
}

struct Net;
impl PseudoFile for Net {
    fn generate(&self) -> Vec<u8> {
        let (rx, tx, socks) = crate::net::stats();
        alloc::format!("net rx {} tx {} socks {}
", rx, tx, socks).into_bytes()
    }
}

struct Null;
impl PseudoFile for Null {
    fn generate(&self) -> Vec<u8> {
        Vec::new()
    }
    fn writable(&self) -> bool {
        true
    }
    fn accept(&self, _data: &[u8]) {}
}

struct Zero;
impl PseudoFile for Zero {
    fn generate(&self) -> Vec<u8> {
        alloc::vec![0u8; 4096]
    }
    fn writable(&self) -> bool {
        true
    }
    fn accept(&self, _data: &[u8]) {}
}

static PSEUDO: Mutex<Vec<Box<dyn PseudoFile>>> = Mutex::new(Vec::new());
static SHADOW: Mutex<Vec<(usize, Vec<usize>)>> = Mutex::new(Vec::new());
static PROC_IDX: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(usize::MAX);

struct ProcStatusStub;

impl PseudoFile for ProcStatusStub {
    fn generate(&self) -> Vec<u8> {
        Vec::new()
    }
}
struct CacheSlot {
    dev: u8,
    used: bool,
    dirty: bool,
    lba: u64,
    stamp: u64,
    dirty_ms: u64,
    data: [u8; 512],
}

static CACHE: Mutex<Vec<CacheSlot>> = Mutex::new(Vec::new());
static CACHE_STATS: Mutex<(u64, u64, u64)> = Mutex::new((0, 0, 0));
static CACHE_CLOCK: AtomicU64 = AtomicU64::new(1);

const FLUSH_AGE_MS: u64 = 2000;

const JOURNAL_MAGIC: &[u8; 8] = b"FCFSJNL\0";
static JOURNAL_LBAS: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static JOURNAL_SEQ: [AtomicU32; 3] = [
    AtomicU32::new(0),
    AtomicU32::new(0),
    AtomicU32::new(0),
];
static JOURNAL_PENDING: [AtomicBool; 3] = [
    AtomicBool::new(false),
    AtomicBool::new(false),
    AtomicBool::new(false),
];
static JOURNAL_TRACK: [AtomicU64; 3] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];
static JOURNAL_LOCKS: [spin::Mutex<()>; 3] = [
    spin::Mutex::new(()),
    spin::Mutex::new(()),
    spin::Mutex::new(()),
];

fn journal_lba_of(dev: u8) -> Option<u64> {
    match JOURNAL_LBAS.lock().get(dev as usize).copied() {
        Some(v) if v != 0 => Some(v),
        _ => None,
    }
}

fn journal_on_flush(dev: u8, lba: u64) {
    if JOURNAL_PENDING[dev as usize].load(Ordering::Relaxed)
        && JOURNAL_TRACK[dev as usize].load(Ordering::Relaxed) == lba
    {
        JOURNAL_PENDING[dev as usize].store(false, Ordering::Relaxed);
    }
}

fn journal_flush_entry(dev: u8) {
    let _g = JOURNAL_LOCKS[dev as usize].lock();
    if !JOURNAL_PENDING[dev as usize].swap(false, Ordering::Relaxed) {
        return;
    }
    let lba = JOURNAL_TRACK[dev as usize].load(Ordering::Relaxed);
    let data = {
        let cache = CACHE.lock();
        cache
            .iter()
            .find(|s| s.used && s.dev == dev && s.lba == lba)
            .map(|s| (s.data, s.dirty))
    };
    if let Some((data, dirty)) = data {
        if dirty && ata::write_sectors(dev as usize, lba, 1, &data) {
            let mut cache = CACHE.lock();
            for s in cache.iter_mut() {
                if s.used && s.dev == dev && s.lba == lba {
                    s.dirty = false;
                    break;
                }
            }
            drop(cache);
            CACHE_STATS.lock().2 += 1;
        }
    }
}

fn journal_log(dev: u8, lba: u64, data: &[u8; 512]) {
    let jl = match journal_lba_of(dev) {
        Some(v) => v,
        None => return,
    };
    if JOURNAL_PENDING[dev as usize].load(Ordering::Relaxed)
        && JOURNAL_TRACK[dev as usize].load(Ordering::Relaxed) != lba
    {
        journal_flush_entry(dev);
    }
    let _g = JOURNAL_LOCKS[dev as usize].lock();
    if JOURNAL_PENDING[dev as usize].load(Ordering::Relaxed) {
        ata::write_sectors(dev as usize, jl + 1, 1, data);
        return;
    }
    let seq = JOURNAL_SEQ[dev as usize].fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    let mut hdr = [0u8; 512];
    hdr[0..8].copy_from_slice(JOURNAL_MAGIC);
    hdr[8..12].copy_from_slice(&seq.to_le_bytes());
    hdr[12..20].copy_from_slice(&lba.to_le_bytes());
    hdr[20..24].copy_from_slice(&1u32.to_le_bytes());
    ata::write_sectors(dev as usize, jl + 1, 1, data);
    ata::write_sectors(dev as usize, jl, 1, &hdr);
    JOURNAL_PENDING[dev as usize].store(true, Ordering::Relaxed);
    JOURNAL_TRACK[dev as usize].store(lba, Ordering::Relaxed);
}

fn journal_reset(dev: u8) {
    JOURNAL_PENDING[dev as usize].store(false, Ordering::Relaxed);
    JOURNAL_SEQ[dev as usize].store(0, Ordering::Relaxed);
    JOURNAL_TRACK[dev as usize].store(0, Ordering::Relaxed);
}

fn journal_replay(dev: u8) {
    let jl = match journal_lba_of(dev) {
        Some(v) => v,
        None => return,
    };
    let mut hdr = [0u8; 512];
    if !ata::read_sectors(dev as usize, jl, 1, &mut hdr) {
        return;
    }
    if hdr[0..8] != JOURNAL_MAGIC[..] || le32(&hdr[20..24]) == 0 {
        return;
    }
    let lba = le64(&hdr[12..20]);
    let mut data = [0u8; 512];
    if !ata::read_sectors(dev as usize, jl + 1, 1, &mut data) {
        return;
    }
    if !ata::write_sectors(dev as usize, lba, 1, &data) {
        return;
    }
    hdr[20..24].copy_from_slice(&0u32.to_le_bytes());
    ata::write_sectors(dev as usize, jl, 1, &hdr);
    log!("fs: dev{} journal replay lba {}", dev, lba);
}

pub fn fs_flush_dev(dev: u8) {
    loop {
        let slot = {
            let mut cache = CACHE.lock();
            let i = match cache
                .iter()
                .position(|s| s.used && s.dirty && s.dev == dev)
            {
                Some(i) => i,
                None => break,
            };
            let out = (cache[i].lba, cache[i].data);
            cache[i].dirty = false;
            out
        };
        if ata::write_sectors(dev as usize, slot.0, 1, &slot.1) {
            journal_on_flush(dev, slot.0);
            CACHE_STATS.lock().2 += 1;
        }
    }
}

fn cache_init() {
    let mut cache = CACHE.lock();
    cache.clear();
    for _ in 0..CACHE_SLOTS {
        cache.push(CacheSlot {
            dev: 0,
            used: false,
            dirty: false,
            lba: 0,
            stamp: 0,
            dirty_ms: 0,
            data: [0; 512],
        });
    }
}

fn cache_pick_victim(cache: &mut Vec<CacheSlot>) -> usize {
    let mut best = 0;
    let mut best_stamp = u64::MAX;
    for i in 0..cache.len() {
        let s = &cache[i];
        let stamp = if s.used { s.stamp } else { 0 };
        if stamp < best_stamp {
            best_stamp = stamp;
            best = i;
        }
        if !s.used {
            break;
        }
    }
    best
}

fn cache_read(dev: u8, lba: u64, buf: &mut [u8; 512]) -> bool {
    {
        let mut cache = CACHE.lock();
        for i in 0..cache.len() {
            if cache[i].used && cache[i].dev == dev && cache[i].lba == lba {
                *buf = cache[i].data;
                cache[i].stamp = CACHE_CLOCK.fetch_add(1, Ordering::Relaxed);
                CACHE_STATS.lock().0 += 1;
                return true;
            }
        }
        CACHE_STATS.lock().1 += 1;
    }

    let mut tmp = [0u8; 512];
    if !ata::read_sectors(dev as usize, lba, 1, &mut tmp) {
        return false;
    }
    let mut cache = CACHE.lock();
    if let Some(i) = cache
        .iter()
        .position(|s| s.used && s.dev == dev && s.lba == lba)
    {
        *buf = cache[i].data;
        cache[i].stamp = CACHE_CLOCK.fetch_add(1, Ordering::Relaxed);
        CACHE_STATS.lock().0 += 1;
        return true;
    }
    let victim = cache_pick_victim(&mut cache);
    let (flushed, fdev, dirty_lba, dirty_data) = if cache[victim].used && cache[victim].dirty {
        (true, cache[victim].dev, cache[victim].lba, cache[victim].data)
    } else {
        (false, 0, 0, [0u8; 512])
    };
    cache[victim].used = true;
    cache[victim].dirty = false;
    cache[victim].dev = dev;
    cache[victim].lba = lba;
    cache[victim].stamp = CACHE_CLOCK.fetch_add(1, Ordering::Relaxed);
    cache[victim].dirty_ms = 0;
    cache[victim].data = tmp;
    *buf = tmp;
    drop(cache);
    if flushed {
        ata::write_sectors(fdev as usize, dirty_lba, 1, &dirty_data);
        journal_on_flush(fdev, dirty_lba);
        CACHE_STATS.lock().2 += 1;
    }
    true
}

fn cache_write(dev: u8, lba: u64, data: &[u8; 512]) -> bool {
    let now = crate::dev::legacy::uptime_ms();
    let mut evict: Option<(u8, u64, [u8; 512])> = None;
    {
        let mut cache = CACHE.lock();
        for i in 0..cache.len() {
            if cache[i].used && cache[i].dev == dev && cache[i].lba == lba {
                if !cache[i].dirty {
                    cache[i].dirty_ms = now;
                }
                cache[i].data = *data;
                cache[i].dirty = true;
                cache[i].stamp = CACHE_CLOCK.fetch_add(1, Ordering::Relaxed);
                drop(cache);
                journal_log(dev, lba, data);
                return true;
            }
        }
        CACHE_STATS.lock().1 += 1;
        let victim = cache_pick_victim(&mut cache);
        if cache[victim].used && cache[victim].dirty {
            evict = Some((cache[victim].dev, cache[victim].lba, cache[victim].data));
        }
        cache[victim].used = true;
        cache[victim].dirty = true;
        cache[victim].dev = dev;
        cache[victim].lba = lba;
        cache[victim].stamp = CACHE_CLOCK.fetch_add(1, Ordering::Relaxed);
        cache[victim].dirty_ms = now;
        cache[victim].data = *data;
    }
    if let Some((edev, elba, edata)) = evict {
        ata::write_sectors(edev as usize, elba, 1, &edata);
        journal_on_flush(edev, elba);
        CACHE_STATS.lock().2 += 1;
    }
    journal_log(dev, lba, data);
    true
}

pub fn cache_flush_aged(now: u64) {
    if !x86_64::instructions::interrupts::are_enabled() {
        return;
    }
    let mut cache = CACHE.lock();
    for i in 0..cache.len() {
        if cache[i].used && cache[i].dirty && now.saturating_sub(cache[i].dirty_ms) >= FLUSH_AGE_MS {
            let dev = cache[i].dev;
            let lba = cache[i].lba;
            let data = cache[i].data;
            cache[i].dirty = false;
            drop(cache);
            ata::write_sectors(dev as usize, lba, 1, &data);
            journal_on_flush(dev, lba);
            CACHE_STATS.lock().2 += 1;
            cache = CACHE.lock();
        }
    }
}

pub fn cache_stats() -> (u64, u64, u64) {
    *CACHE_STATS.lock()
}

fn le32(b: &[u8]) -> u64 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64
}

fn le64(b: &[u8]) -> u64 {
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

pub type DirEnt = ([u8; 16], u8, u32, u32);

// the volume-driver interface behind the VFS layer: tree operations below
// never touch FAT tables, cluster chains or directory sectors directly,
// everything goes through a superblock's volume. the sector cache and the
// journal live under this interface and are shared by all volumes. the
// storage ops (clusters, FAT cells) are per-driver; the FCFSv3 format
// logic on top is shared and lives in the vol_* helpers.
pub trait Volume: Send {
    fn dev(&self) -> u8;
    fn read_cluster(&self, c: u32, out: &mut [u8; 512]) -> bool;
    fn write_cluster(&mut self, c: u32, data: &[u8; 512]) -> bool;
    fn fat_entry(&self, c: u32) -> Option<u32>;
    fn set_fat_entry(&mut self, c: u32, v: u32);
    fn write_back_fat(&mut self, entry: usize);
    fn alloc_cluster(&mut self) -> Option<u32>;
    fn chain(&mut self, start: u32) -> Option<Vec<u32>>;
    fn extend_chain(&mut self, tail: u32) -> Option<u32>;
    fn free_chain(&mut self, start: u32);
    fn dir_entries(&mut self, start: u32) -> Option<Vec<DirEnt>>;
    fn init_dir(&mut self, c: u32) -> bool;
    fn dir_append(
        &mut self,
        dir_start: u32,
        name: [u8; 16],
        kind: u8,
        start: u32,
        size: u32,
    ) -> Option<()>;
    fn tombstone(&mut self, dir_start: u32, name: &[u8; 16]) -> bool;
    fn rename_entry(&mut self, dir_start: u32, old: &[u8; 16], new: &[u8; 16]) -> bool;
    fn set_entry_size(&mut self, dir_start: u32, name: &[u8; 16], size: u32);
}

// FCFSv3 format logic shared by every driver, over the storage ops
fn vol_chain(v: &mut dyn Volume, start: u32) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    let mut cur = start;
    loop {
        out.push(cur);
        match v.fat_entry(cur) {
            Some(EOC) => break,
            Some(n) if n != 0 => cur = n,
            _ => break,
        }
        if out.len() > 4096 {
            return None;
        }
    }
    Some(out)
}

fn vol_extend_chain(v: &mut dyn Volume, tail: u32) -> Option<u32> {
    let new = v.alloc_cluster()?;
    v.set_fat_entry(tail, new);
    v.write_back_fat(tail as usize);
    Some(new)
}

fn vol_free_chain(v: &mut dyn Volume, start: u32) {
    let clusters = match vol_chain(v, start) {
        Some(c) => c,
        None => return,
    };
    for c in &clusters {
        v.set_fat_entry(*c, 0);
    }
    let mut touched: Vec<usize> = Vec::new();
    for c in clusters {
        let s = c as usize / ENTRIES_PER_SECTOR;
        if !touched.contains(&s) {
            touched.push(s);
        }
    }
    for s in touched {
        v.write_back_fat(s * ENTRIES_PER_SECTOR);
    }
}

fn vol_dir_entries(v: &mut dyn Volume, start: u32) -> Option<Vec<DirEnt>> {
    let mut out = Vec::new();
    let clusters = match vol_chain(v, start) {
        Some(c) => c,
        None => {
            log!("fs: chain fail c={}", start);
            return None;
        }
    };
    for c in clusters {
        let mut buf = [0u8; 512];
        if !v.read_cluster(c, &mut buf) {
            log!("fs: cluster read fail c={} dev={}", c, v.dev());
            return None;
        }
        if &buf[0..8] != DIR_MAGIC {
            return None;
        }
        let count = le32(&buf[8..12]).min(DIR_ENTRIES_PER_CLUSTER as u64) as usize;
        for i in 0..count {
            let off = 16 + i * 28;
            let kind = buf[off + 16];
            if kind == TOMBSTONE {
                continue;
            }
            let mut name = [0u8; 16];
            name.copy_from_slice(&buf[off..off + 16]);
            let start = le32(&buf[off + 20..off + 24]) as u32;
            let size = le32(&buf[off + 24..off + 28]) as u32;
            out.push((name, kind, start, size));
        }
    }
    Some(out)
}

fn vol_init_dir(v: &mut dyn Volume, c: u32) -> bool {
    let mut buf = [0u8; 512];
    buf[0..8].copy_from_slice(DIR_MAGIC);
    buf[8..12].copy_from_slice(&0u32.to_le_bytes());
    v.write_cluster(c, &buf)
}

fn vol_dir_append(
    v: &mut dyn Volume,
    dir_start: u32,
    name: [u8; 16],
    kind: u8,
    start: u32,
    size: u32,
) -> Option<()> {
    let clusters = vol_chain(v, dir_start)?;
    for c in clusters {
        let mut buf = [0u8; 512];
        if !v.read_cluster(c, &mut buf) {
            return None;
        }
        if &buf[0..8] != DIR_MAGIC {
            return None;
        }
        let count = le32(&buf[8..12]) as usize;
        let mut reused = None;
        for i in 0..count {
            if buf[16 + i * 28 + 16] == TOMBSTONE {
                reused = Some(i);
                break;
            }
        }
        let off = match reused {
            Some(i) => 16 + i * 28,
            None => {
                if count >= DIR_ENTRIES_PER_CLUSTER {
                    continue;
                }
                buf[8..12].copy_from_slice(&((count + 1) as u32).to_le_bytes());
                16 + count * 28
            }
        };
        buf[off..off + 16].copy_from_slice(&name);
        buf[off + 16] = kind;
        buf[off + 20..off + 24].copy_from_slice(&start.to_le_bytes());
        buf[off + 24..off + 28].copy_from_slice(&size.to_le_bytes());
        return if v.write_cluster(c, &buf) { Some(()) } else { None };
    }
    let last = *vol_chain(v, dir_start)?.last()? as u32;
    let new = vol_extend_chain(v, last)?;
    let mut buf = [0u8; 512];
    buf[0..8].copy_from_slice(DIR_MAGIC);
    buf[8..12].copy_from_slice(&1u32.to_le_bytes());
    buf[16..32].copy_from_slice(&name);
    buf[32] = kind;
    buf[36..40].copy_from_slice(&start.to_le_bytes());
    buf[40..44].copy_from_slice(&size.to_le_bytes());
    if v.write_cluster(new, &buf) {
        Some(())
    } else {
        None
    }
}

fn vol_tombstone(v: &mut dyn Volume, dir_start: u32, name: &[u8; 16]) -> bool {
    let clusters = match vol_chain(v, dir_start) {
        Some(c) => c,
        None => return false,
    };
    for c in clusters {
        let mut buf = [0u8; 512];
        if !v.read_cluster(c, &mut buf) {
            return false;
        }
        let count = le32(&buf[8..12]).min(DIR_ENTRIES_PER_CLUSTER as u64) as usize;
        for i in 0..count {
            let off = 16 + i * 28;
            let mut cur = [0u8; 16];
            cur.copy_from_slice(&buf[off..off + 16]);
            if &cur == name && buf[off + 16] != TOMBSTONE {
                buf[off + 16] = TOMBSTONE;
                return v.write_cluster(c, &buf);
            }
        }
    }
    false
}

fn vol_rename_entry(v: &mut dyn Volume, dir_start: u32, old: &[u8; 16], new: &[u8; 16]) -> bool {
    let clusters = match vol_chain(v, dir_start) {
        Some(c) => c,
        None => return false,
    };
    for c in clusters {
        let mut buf = [0u8; 512];
        if !v.read_cluster(c, &mut buf) {
            return false;
        }
        let count = le32(&buf[8..12]).min(DIR_ENTRIES_PER_CLUSTER as u64) as usize;
        for i in 0..count {
            let off = 16 + i * 28;
            let mut cur = [0u8; 16];
            cur.copy_from_slice(&buf[off..off + 16]);
            if &cur == old && buf[off + 16] != TOMBSTONE {
                buf[off..off + 16].copy_from_slice(new);
                return v.write_cluster(c, &buf);
            }
        }
    }
    false
}

fn vol_set_entry_size(v: &mut dyn Volume, dir_start: u32, name: &[u8; 16], size: u32) {
    let clusters = match vol_chain(v, dir_start) {
        Some(c) => c,
        None => return,
    };
    for c in clusters {
        let mut buf = [0u8; 512];
        if !v.read_cluster(c, &mut buf) {
            return;
        }
        let count = le32(&buf[8..12]).min(DIR_ENTRIES_PER_CLUSTER as u64) as usize;
        for i in 0..count {
            let off = 16 + i * 28;
            if buf[off + 16] == TOMBSTONE {
                continue;
            }
            let mut cur = [0u8; 16];
            cur.copy_from_slice(&buf[off..off + 16]);
            if &cur == name {
                buf[off + 24..off + 28].copy_from_slice(&size.to_le_bytes());
                v.write_cluster(c, &buf);
                return;
            }
        }
    }
}

// FAT-on-md driver: FCFSv3 volumes on ATA devices.
pub struct FatVolume {
    dev: u8,
    fat: Vec<u32>,
    fat_lba: u64,
    data_start: u64,
}

impl FatVolume {
    fn lba(&self, c: u32) -> u64 {
        self.data_start + c as u64
    }
}

impl Volume for FatVolume {
    fn dev(&self) -> u8 {
        self.dev
    }

    fn read_cluster(&self, c: u32, out: &mut [u8; 512]) -> bool {
        cache_read(self.dev, self.lba(c), out)
    }

    fn write_cluster(&mut self, c: u32, data: &[u8; 512]) -> bool {
        cache_write(self.dev, self.lba(c), data)
    }

    fn fat_entry(&self, c: u32) -> Option<u32> {
        self.fat.get(c as usize).copied()
    }

    fn set_fat_entry(&mut self, c: u32, v: u32) {
        if (c as usize) < self.fat.len() {
            self.fat[c as usize] = v;
        }
    }

    fn write_back_fat(&mut self, entry: usize) {
        let sector = entry / ENTRIES_PER_SECTOR;
        let mut buf = [0u8; 512];
        for i in 0..ENTRIES_PER_SECTOR {
            let idx = sector * ENTRIES_PER_SECTOR + i;
            let v = self.fat.get(idx).copied().unwrap_or(0);
            buf[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        cache_write(self.dev, self.fat_lba + sector as u64, &buf);
    }

    fn alloc_cluster(&mut self) -> Option<u32> {
        let mut free = None;
        for i in 0..self.fat.len() {
            if self.fat[i] == 0 {
                free = Some(i);
                break;
            }
        }
        match free {
            Some(i) => {
                self.fat[i] = EOC;
                self.write_back_fat(i);
                Some(i as u32)
            }
            None => None,
        }
    }

    fn chain(&mut self, start: u32) -> Option<Vec<u32>> {
        vol_chain(self, start)
    }

    fn extend_chain(&mut self, tail: u32) -> Option<u32> {
        vol_extend_chain(self, tail)
    }

    fn free_chain(&mut self, start: u32) {
        vol_free_chain(self, start)
    }

    fn tombstone(&mut self, dir_start: u32, name: &[u8; 16]) -> bool {
        vol_tombstone(self, dir_start, name)
    }

    fn rename_entry(&mut self, dir_start: u32, old: &[u8; 16], new: &[u8; 16]) -> bool {
        vol_rename_entry(self, dir_start, old, new)
    }


    fn dir_entries(&mut self, start: u32) -> Option<Vec<DirEnt>> {
        vol_dir_entries(self, start)
    }

    fn init_dir(&mut self, c: u32) -> bool {
        vol_init_dir(self, c)
    }

    fn dir_append(
        &mut self,
        dir_start: u32,
        name: [u8; 16],
        kind: u8,
        start: u32,
        size: u32,
    ) -> Option<()> {
        vol_dir_append(self, dir_start, name, kind, start, size)
    }

    fn set_entry_size(&mut self, dir_start: u32, name: &[u8; 16], size: u32) {
        vol_set_entry_size(self, dir_start, name, size)
    }
}

// second volume driver: a heap-backed FCFSv3 volume with no block device
// at all - clusters are boxed sectors in RAM, the FAT is a plain vector.
// everything above the storage ops (format logic, tree ops, umount) works
// unchanged over it.
pub const RAM_CLUSTERS: usize = 128;

pub struct RamVolume {
    fat: Vec<u32>,
    clusters: Vec<Option<Box<[u8; 512]>>>,
}

impl RamVolume {
    pub fn new() -> Self {
        Self {
            fat: alloc::vec![0u32; RAM_CLUSTERS],
            clusters: Vec::new(),
        }
    }

    // fresh empty volume with an initialized root directory in cluster 0
    pub fn format(&mut self) -> bool {
        self.fat[0] = EOC;
        let mut buf = [0u8; 512];
        buf[0..8].copy_from_slice(DIR_MAGIC);
        buf[8..12].copy_from_slice(&0u32.to_le_bytes());
        self.write_cluster(0, &buf)
    }
}

impl Volume for RamVolume {
    fn dev(&self) -> u8 {
        RAM_DEV
    }

    fn read_cluster(&self, c: u32, out: &mut [u8; 512]) -> bool {
        match self.clusters.get(c as usize) {
            Some(Some(s)) => {
                out.copy_from_slice(&**s);
                true
            }
            _ => false,
        }
    }

    fn write_cluster(&mut self, c: u32, data: &[u8; 512]) -> bool {
        let i = c as usize;
        if i >= RAM_CLUSTERS {
            return false;
        }
        if self.clusters.len() <= i {
            self.clusters.resize(i + 1, None);
        }
        self.clusters[i] = Some(alloc::boxed::Box::new(*data));
        true
    }

    fn fat_entry(&self, c: u32) -> Option<u32> {
        self.fat.get(c as usize).copied()
    }

    fn set_fat_entry(&mut self, c: u32, v: u32) {
        if (c as usize) < self.fat.len() {
            self.fat[c as usize] = v;
        }
    }

    fn write_back_fat(&mut self, _entry: usize) {}

    fn alloc_cluster(&mut self) -> Option<u32> {
        for i in 0..self.fat.len() {
            if self.fat[i] == 0 {
                self.fat[i] = EOC;
                return Some(i as u32);
            }
        }
        None
    }

    fn chain(&mut self, start: u32) -> Option<Vec<u32>> {
        vol_chain(self, start)
    }

    fn extend_chain(&mut self, tail: u32) -> Option<u32> {
        vol_extend_chain(self, tail)
    }

    fn free_chain(&mut self, start: u32) {
        vol_free_chain(self, start)
    }

    fn dir_entries(&mut self, start: u32) -> Option<Vec<DirEnt>> {
        vol_dir_entries(self, start)
    }

    fn init_dir(&mut self, c: u32) -> bool {
        vol_init_dir(self, c)
    }

    fn dir_append(
        &mut self,
        dir_start: u32,
        name: [u8; 16],
        kind: u8,
        start: u32,
        size: u32,
    ) -> Option<()> {
        vol_dir_append(self, dir_start, name, kind, start, size)
    }

    fn tombstone(&mut self, dir_start: u32, name: &[u8; 16]) -> bool {
        vol_tombstone(self, dir_start, name)
    }

    fn rename_entry(&mut self, dir_start: u32, old: &[u8; 16], new: &[u8; 16]) -> bool {
        vol_rename_entry(self, dir_start, old, new)
    }

    fn set_entry_size(&mut self, dir_start: u32, name: &[u8; 16], size: u32) {
        vol_set_entry_size(self, dir_start, name, size)
    }
}

fn add_dir_children(dir_idx: usize, c: u32, sb: u16, depth: usize, stats: &mut (u32, u32)) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let entries = match with_volume(sb, |v| v.dir_entries(c)) {
        Some(e) => e,
        None => {
            log!("fs: dir chain fail c={} sb={} depth={}", c, sb, depth);
            return false;
        }
    };
    for (name, kind, start, size) in entries {
        let idx = TREE.lock().len();
        {
            let mut tree = TREE.lock();
            tree.push(Node {
                name,
                kind,
                sb,
                start,
                size: size as u64,
                parent: dir_idx,
                children: Vec::new(),
                freed: false,
                pseudo: 0,
                mounted: false,
            });
            tree[dir_idx].children.push(idx);
        }
        match kind {
            KIND_FILE => {
                stats.1 += 1;
            }
            KIND_DIR => {
                stats.0 += 1;
                if !add_dir_children(idx, start, sb, depth + 1, stats) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

fn init_device(dev: usize) -> Option<(u32, FatVolume)> {
    let mut sector = [0u8; 512];
    if !cache_read(dev as u8, SB_LBA, &mut sector) {
        if dev > 0 {
            log!("fs: dev{} sb read fail", dev);
        }
        return None;
    }
    if &sector[0..8] != SB_MAGIC {
        if dev > 0 {
            log!(
                "fs: dev{} sb magic {:02x} {:02x} {:02x} {:02x}",
                dev,
                sector[0],
                sector[1],
                sector[2],
                sector[3]
            );
        }
        return None;
    }
    let root_cluster = le32(&sector[8..12]) as u32;
    let fat_lba = le32(&sector[12..16]);
    let fat_sectors = le32(&sector[16..20]).max(1);
    let data_start = le32(&sector[20..24]);
    let journal_lba = le32(&sector[24..28]);
    {
        let mut jb = JOURNAL_LBAS.lock();
        if jb.len() <= dev {
            jb.resize(dev + 1, 0);
        }
        jb[dev] = journal_lba;
    }
    journal_reset(dev as u8);
    if journal_lba != 0 {
        journal_replay(dev as u8);
    }
    let mut fat = Vec::new();
    for s in 0..fat_sectors {
        let mut buf = [0u8; 512];
        if !cache_read(dev as u8, fat_lba + s, &mut buf) {
            return None;
        }
        for i in 0..ENTRIES_PER_SECTOR {
            fat.push(le32(&buf[i * 4..i * 4 + 4]) as u32);
        }
    }
    Some(FatVolume {
        dev: dev as u8,
        fat,
        fat_lba,
        data_start,
    })
    .map(|v| (root_cluster, v))
}

pub fn init() -> bool {
    cache_init();
    let (root_cluster, vol) = match init_device(0) {
        Some(v) => v,
        None => {
            log!("fs: superblock parse failed");
            return false;
        }
    };
    let mut stats = (0u32, 0u32);
    let root_name = [0u8; 16];
    {
        let mut tree = TREE.lock();
        tree.push(Node {
            name: root_name,
            kind: KIND_DIR,
            sb: 0,
            start: root_cluster,
            size: 0,
            parent: 0,
            children: Vec::new(),
            freed: false,
            pseudo: 0,
            mounted: false,
        });
    }
    SUPERBLOCKS.lock().push(Superblock {
        volume: spin::Mutex::new(Box::new(vol)),
        root_node: 0,
    });
    if !add_dir_children(0, root_cluster, 0, 1, &mut stats) {
        log!("fs: tree parse failed");
        return false;
    }
    log!("fs: {} dirs, {} files", stats.0, stats.1);
    true
}

// the root cluster comes back from init_device together with the volume


pub fn mount_pseudo(path: &[u8], entries: Vec<(&'static str, Box<dyn PseudoFile>)>) -> bool {
    let node = match resolve_dir(path) {
        Some(n) => n,
        None => {
            log!("fs: pseudo resolve fail {}", core::str::from_utf8(path).unwrap_or("?"));
            return false;
        }
    };
    let (kind, empty) = {
        let tree = TREE.lock();
        (tree[node].kind, tree[node].children.is_empty())
    };
    if kind != KIND_DIR || !empty {
        log!("fs: pseudo not dir {} kind {} empty {}", core::str::from_utf8(path).unwrap_or("?"), kind, empty);
        return false;
    }
    let parent_sb = TREE.lock().get(node).map(|n| n.sb).unwrap_or(0);
    let mut ps = PSEUDO.lock();
    for (name, file) in entries {
        let b = name.as_bytes();
        if b.is_empty() || b.len() > 16 {
            continue;
        }
        let mut nb = [0u8; 16];
        nb[..b.len()].copy_from_slice(b);
        let idx = ps.len() as u32;
        ps.push(file);
        let mut tree = TREE.lock();
        tree.push(Node {
            name: nb,
            kind: KIND_PSEUDO,
            sb: parent_sb,
            start: 0,
            size: 0,
            parent: node,
            children: Vec::new(),
            freed: false,
            pseudo: idx,
            mounted: false,
        });
        let child = tree.len() - 1;
        tree[node].children.push(child);
    }
    let n = ps.len();
    drop(ps);
    dentry_bump();
    log!(
        "fs: pseudo {} ({} files)",
        core::str::from_utf8(path).unwrap_or("?"),
        n
    );
    true
}

pub fn mount_pseudo_boot() {
    if mkdir(b"/proc") {
        mount_pseudo(
            b"/proc",
            alloc::vec![
                ("uptime", Box::new(Uptime)),
                ("meminfo", Box::new(Meminfo)),
                ("version", Box::new(Version)),
                ("tasks", Box::new(Tasks)),
                ("dentry", Box::new(Dentry)),
                ("net", Box::new(Net)),
            ],
        );
        PSEUDO.lock().push(Box::new(ProcStatusStub));
        PROC_IDX.store(PSEUDO.lock().len() - 1, core::sync::atomic::Ordering::Relaxed);
    }
    if mkdir(b"/dev") {
        mount_pseudo(
            b"/dev",
            alloc::vec![("null", Box::new(Null)), ("zero", Box::new(Zero))],
        );
    }
}

pub fn mount_boot() {
    for (dev, path) in [(1usize, "/data".as_bytes()), (2usize, "/extra".as_bytes())] {
        if mkdir(path) {
            if mount_dev(dev, path) {
                continue;
            }
        }
        log!("fs: dev{} mount failed at {}", dev, core::str::from_utf8(path).unwrap_or("?"));
    }
}

pub fn mount_dev(dev: usize, path: &[u8]) -> bool {
    if dev >= ata::MAX_DEVICES {
        return false;
    }
    if !ata::init(dev) {
        if dev > 0 {
            log!("fs: dev{} ata init fail", dev);
        }
        return false;
    }
    let node = match resolve_dir(path) {
        Some(n) => n,
        None => {
            if dev > 0 {
                log!("fs: dev{} resolve {} fail", dev, core::str::from_utf8(path).unwrap_or("?"));
            }
            return false;
        }
    };
    let (kind, children) = {
        let tree = TREE.lock();
        (tree[node].kind, tree[node].children.clone())
    };
    if kind != KIND_DIR || !children.is_empty() && SHADOW.lock().iter().any(|(n, _)| *n == node) {
        if dev > 0 {
            log!("fs: dev{} kind/shadow fail", dev);
        }
        return false;
    }
    let (root_cluster, vol) = match init_device(dev) {
        Some(r) => r,
        None => {
            if dev > 0 {
                log!("fs: dev{} init_device fail", dev);
            }
            return false;
        }
    };
    if !children.is_empty() {
        SHADOW.lock().push((node, children));
    }
    let sb_id = SUPERBLOCKS.lock().len() as u16;
    SUPERBLOCKS.lock().push(Superblock {
        volume: spin::Mutex::new(Box::new(vol)),
        root_node: node,
    });
    {
        let mut tree = TREE.lock();
        tree[node].children.clear();
        tree[node].mounted = true;
    }
    dentry_bump();
    let mut stats = (0u32, 0u32);
    if !add_dir_children(node, root_cluster, sb_id, 1, &mut stats) {
        if dev > 0 {
            log!("fs: dev{} add_dir_children fail rc={}", dev, root_cluster);
        }
        return false;
    }
    log!(
        "fs: mounted dev{} at {} ({} dirs, {} files)",
        dev,
        core::str::from_utf8(path).unwrap_or("?"),
        stats.0,
        stats.1
    );
    true
}

// mount a fresh heap-backed volume at a directory: the second driver
// behind the same Volume interface, no ata device or superblock sector
pub fn mount_ram(path: &[u8]) -> bool {
    let node = match resolve_dir(path) {
        Some(n) => n,
        None => return false,
    };
    let (kind, children) = {
        let tree = TREE.lock();
        (tree[node].kind, tree[node].children.clone())
    };
    if kind != KIND_DIR || (!children.is_empty() && SHADOW.lock().iter().any(|(n, _)| *n == node)) {
        return false;
    }
    let mut vol = RamVolume::new();
    if !vol.format() {
        return false;
    }
    if !children.is_empty() {
        SHADOW.lock().push((node, children));
    }
    let sb_id = SUPERBLOCKS.lock().len() as u16;
    SUPERBLOCKS.lock().push(Superblock {
        volume: spin::Mutex::new(Box::new(vol)),
        root_node: node,
    });
    {
        let mut tree = TREE.lock();
        tree[node].children.clear();
        tree[node].mounted = true;
    }
    dentry_bump();
    log!(
        "fs: ram volume mounted at {}",
        core::str::from_utf8(path).unwrap_or("?")
    );
    true
}

fn is_in_subtree(root: usize, node: usize) -> bool {
    if root == node {
        return true;
    }
    let mut cur = node;
    let tree = TREE.lock();
    for _ in 0..64 {
        if cur == 0 {
            return false;
        }
        cur = tree[cur].parent;
        if cur == root {
            return true;
        }
    }
    false
}

pub fn umount(path: &[u8], open_files: &[usize]) -> u64 {
    let node = match resolve_dir(path) {
        Some(n) => n,
        None => return crate::proc::err(crate::proc::ENOENT),
    };
    let (kind, mounted) = {
        let tree = TREE.lock();
        (tree[node].kind, tree[node].mounted)
    };
    if kind != KIND_DIR || !mounted {
        return crate::proc::err(crate::proc::EINVAL);
    }
    for &f in open_files {
        if is_in_subtree(node, f) {
            return crate::proc::err(crate::proc::EBUSY);
        }
    }
    let shadow = {
        let mut sh = SHADOW.lock();
        match sh.iter().position(|(n, _)| *n == node) {
            Some(i) => sh.remove(i).1,
            None => Vec::new(),
        }
    };
    {
        let mut tree = TREE.lock();
        tree[node].children = shadow;
        tree[node].mounted = false;
    }
    dentry_bump();
    log!(
        "fs: umounted {}",
        core::str::from_utf8(path).unwrap_or("?")
    );
    0
}

fn digits16(mut v: u64) -> [u8; 16] {
    let mut buf = [0u8; 16];
    if v == 0 {
        buf[0] = b'0';
        return buf;
    }
    let mut tmp = [0u8; 20];
    let mut n = 0;
    while v > 0 {
        tmp[n] = b'0' + (v % 10) as u8;
        v /= 10;
        n += 1;
    }
    for i in 0..n {
        buf[i] = tmp[n - 1 - i];
    }
    buf
}

pub fn proc_pid_node(pid: u64) -> bool {
    let dir = match resolve_dir(b"/proc") {
        Some(n) => n,
        None => return false,
    };
    let nb = digits16(pid);
    let idx = PROC_IDX.load(core::sync::atomic::Ordering::Relaxed);
    if idx == usize::MAX {
        return false;
    }
    let mut tree = TREE.lock();
    if tree[dir].kind != KIND_DIR {
        return false;
    }
    if tree[dir].children.iter().any(|&c| tree[c].name == nb) {
        return true;
    }
    let parent_sb = tree[dir].sb;
    tree.push(Node {
        name: nb,
        kind: KIND_PSEUDO,
        sb: parent_sb,
        start: 0,
        size: pid,
        parent: dir,
        children: Vec::new(),
        freed: false,
        pseudo: idx as u32,
        mounted: false,
    });
    let child = tree.len() - 1;
    tree[dir].children.push(child);
    dentry_bump();
    true
}

pub fn proc_status_text(pid: u64) -> Vec<u8> {
    crate::proc::proc_status_for(pid).unwrap_or_default()
}

pub fn mkfifo(path: &[u8], handle: u64) -> bool {
    let (dir_path, name) = match split_parent(path) {
        Some(v) => v,
        None => return false,
    };
    let name_b = match name_bytes16(name) {
        Some(v) => v,
        None => return false,
    };
    let dir = match resolve_dir(dir_path) {
        Some(n) => n,
        None => return false,
    };
    let mut tree = TREE.lock();
    if tree[dir].children.iter().any(|&c| tree[c].name == name_b) {
        return false;
    }
    let parent_sb = tree[dir].sb;
    tree.push(Node {
        name: name_b,
        kind: KIND_FIFO,
        sb: parent_sb,
        start: handle.min(u32::MAX as u64) as u32,
        size: 0,
        parent: dir,
        children: Vec::new(),
        freed: false,
        pseudo: 0,
        mounted: false,
    });
    let child = tree.len() - 1;
    tree[dir].children.push(child);
    dentry_bump();
    true
}

pub fn lookup(path: &[u8]) -> Option<usize> {
    let tree_len = TREE.lock().len();
    if tree_len == 0 {
        return None;
    }
    let (dir_path, name) = split_parent(path)?;
    let name_b = name_bytes16(name)?;
    let dir = resolve_dir(dir_path)?;
    find_child_in(dir, &name_b)
}

fn unlink_disk(node: usize) -> bool {
    let (kind, parent, name) = {
        let tree = TREE.lock();
        let n = &tree[node];
        (n.kind, n.parent, n.name)
    };
    if kind == KIND_DEAD {
        return false;
    }
    let (dir_start, psb) = {
        let tree = TREE.lock();
        (tree[parent].start, tree[parent].sb)
    };
    if !with_volume(psb, |v| v.tombstone(dir_start, &name)) {
        return false;
    }
    let mut tree = TREE.lock();
    tree[node].kind = KIND_DEAD;
    tree[node].children.clear();
    tree[parent].children.retain(|&i| i != node);
    dentry_bump();
    true
}

fn unlink_node(node: usize) -> bool {
    let (kind, freed, empty) = {
        let tree = TREE.lock();
        let n = &tree[node];
        (n.kind, n.freed, n.children.is_empty())
    };
    if freed {
        return false;
    }
    if kind == KIND_DIR && !empty {
        return false;
    }
    if !unlink_disk(node) {
        return false;
    }
    release_if_dead(node);
    true
}

fn names_on(sb: u16, start: u32) -> u32 {
    TREE.lock()
        .iter()
        .filter(|n| n.sb == sb && n.start == start && n.kind == KIND_FILE)
        .count() as u32
}

fn release_if_dead(node: usize) {
    let (sb, start, freed) = {
        let tree = TREE.lock();
        let n = &tree[node];
        (n.sb, n.start, n.freed)
    };
    if freed {
        return;
    }
    if names_on(sb, start) > 0 {
        return;
    }
    if crate::proc::fd_count_on_data(sb_dev(sb), start) > 0 {
        return;
    }
    with_volume(sb, |v| v.free_chain(start));
    let mut tree = TREE.lock();
    for n in tree.iter_mut() {
        if n.sb == sb && n.start == start && n.kind == KIND_DEAD {
            n.freed = true;
        }
    }
}

pub fn unlink_fifo(node: usize) -> bool {
    let (kind, freed, parent) = {
        let tree = TREE.lock();
        let n = &tree[node];
        (n.kind, n.freed, n.parent)
    };
    if freed || kind != KIND_FIFO {
        return false;
    }
    let mut tree = TREE.lock();
    tree[node].kind = KIND_DEAD;
    tree[node].freed = true;
    tree[parent].children.retain(|&i| i != node);
    dentry_bump();
    true
}

pub fn unlink_soft(node: usize) -> bool {
    let freed = {
        let tree = TREE.lock();
        tree[node].freed
    };
    if freed {
        return false;
    }
    unlink_disk(node)
}

pub fn on_last_close(node: usize) {
    let (kind, freed) = {
        let tree = TREE.lock();
        let n = &tree[node];
        (n.kind, n.freed)
    };
    if kind != KIND_DEAD || freed {
        return;
    }
    release_if_dead(node);
}

fn rmtree_node(node: usize) -> bool {
    let (kind, children) = {
        let tree = TREE.lock();
        let n = &tree[node];
        (n.kind, n.children.clone())
    };
    if kind == KIND_DEAD {
        return false;
    }
    for c in children {
        let ckind = {
            let tree = TREE.lock();
            tree[c].kind
        };
        if ckind == KIND_DIR {
            if !rmtree_node(c) {
                return false;
            }
        } else if !unlink_node(c) {
            return false;
        }
    }
    unlink_node(node)
}

pub fn rmtree(path: &[u8]) -> bool {
    let tree_len = TREE.lock().len();
    if tree_len == 0 {
        return false;
    }
    match lookup(path) {
        Some(node) => {
            let is_dir = {
                let tree = TREE.lock();
                tree[node].kind == KIND_DIR
            };
            if !is_dir {
                return false;
            }
            rmtree_node(node)
        }
        None => false,
    }
}

pub fn unlink(path: &[u8]) -> bool {
    let tree_len = TREE.lock().len();
    if tree_len == 0 {
        return false;
    }
    let node = match lookup(path) {
        Some(n) => n,
        None => return false,
    };
    let is_file = {
        let tree = TREE.lock();
        tree[node].kind == KIND_FILE
    };
    if !is_file {
        return false;
    }
    unlink_node(node)
}

pub fn rmdir(path: &[u8]) -> bool {
    let tree_len = TREE.lock().len();
    if tree_len == 0 {
        return false;
    }
    match lookup(path) {
        Some(node) => {
            let is_dir = {
                let tree = TREE.lock();
                tree[node].kind == KIND_DIR
            };
            if !is_dir {
                return false;
            }
            unlink_node(node)
        }
        None => false,
    }
}

pub fn link(old: &[u8], new: &[u8]) -> bool {
    let tree_len = TREE.lock().len();
    if tree_len == 0 {
        return false;
    }
    let onode = match lookup(old) {
        Some(n) => n,
        None => return false,
    };
    let (kind, sb, start, size) = {
        let tree = TREE.lock();
        let n = &tree[onode];
        (n.kind, n.sb, n.start, n.size)
    };
    if kind != KIND_FILE {
        return false;
    }
    let (ndir_path, nname) = match split_parent(new) {
        Some(p) => p,
        None => return false,
    };
    let nname_b = match name_bytes16(nname) {
        Some(n) => n,
        None => return false,
    };
    let ndir = match resolve_dir(ndir_path) {
        Some(d) => d,
        None => return false,
    };
    if find_child_in(ndir, &nname_b).is_some() {
        return false;
    }
    let (ndir_start, ndir_sb) = {
        let tree = TREE.lock();
        (tree[ndir].start, tree[ndir].sb)
    };
    if with_volume(ndir_sb, |v| {
        v.dir_append(ndir_start, nname_b, KIND_FILE, start, size as u32)
    })
    .is_none()
    {
        return false;
    }
    let mut tree = TREE.lock();
    tree.push(Node {
        name: nname_b,
        kind: KIND_FILE,
        sb,
        start,
        size,
        parent: ndir,
        children: Vec::new(),
        freed: false,
        pseudo: 0,
        mounted: false,
    });
    let idx = tree.len() - 1;
    tree[ndir].children.push(idx);
    dentry_bump();
    true
}

pub fn rename(old: &[u8], new: &[u8]) -> bool {
    let tree_len = TREE.lock().len();
    if tree_len == 0 {
        return false;
    }
    let (odir_path, oname) = match split_parent(old) {
        Some(p) => p,
        None => return false,
    };
    let oname_b = match name_bytes16(oname) {
        Some(n) => n,
        None => return false,
    };
    let (ndir_path, nname) = match split_parent(new) {
        Some(p) => p,
        None => return false,
    };
    let nname_b = match name_bytes16(nname) {
        Some(n) => n,
        None => return false,
    };
    let odir = match resolve_dir(odir_path) {
        Some(d) => d,
        None => return false,
    };
    let ndir = match resolve_dir(ndir_path) {
        Some(d) => d,
        None => return false,
    };
    let onode = match find_child_in(odir, &oname_b) {
        Some(n) => n,
        None => return false,
    };
    let (kind, start, size) = {
        let tree = TREE.lock();
        let n = &tree[onode];
        (n.kind, n.start, n.size)
    };
    if find_child_in(ndir, &nname_b).is_some() {
        return false;
    }
    if odir == ndir {
        let (dir_start, osb) = {
            let tree = TREE.lock();
            (tree[odir].start, tree[odir].sb)
        };
        if !with_volume(osb, |v| v.rename_entry(dir_start, &oname_b, &nname_b)) {
            return false;
        }
        let mut tree = TREE.lock();
        tree[onode].name = nname_b;
        dentry_bump();
        true
    } else {
        if kind == KIND_DIR {
            let mut cur = ndir;
            loop {
                if cur == onode {
                    return false;
                }
                let parent = {
                    let tree = TREE.lock();
                    tree[cur].parent
                };
                if cur == parent {
                    break;
                }
                cur = parent;
            }
        }
        let (odir_start, osb) = {
            let tree = TREE.lock();
            (tree[odir].start, tree[odir].sb)
        };
        let (ndir_start, nsb) = {
            let tree = TREE.lock();
            (tree[ndir].start, tree[ndir].sb)
        };
        if with_volume(nsb, |v| {
            v.dir_append(ndir_start, nname_b, kind, start, size as u32)
        })
        .is_none()
        {
            return false;
        }
        if !with_volume(osb, |v| v.tombstone(odir_start, &oname_b)) {
            return false;
        }
        let mut tree = TREE.lock();
        tree[odir].children.retain(|&i| i != onode);
        tree[ndir].children.push(onode);
        tree[onode].parent = ndir;
        tree[onode].name = nname_b;
        dentry_bump();
        true
    }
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

// dentry cache: resolved (parent, name) -> child (positive and negative
// entries). every tree mutation bumps DENTRY_GEN, so stale entries die
// without per-entry invalidation bookkeeping; capacity is LRU by stamp.
const DENTRY_SLOTS: usize = 128;

struct DentrySlot {
    parent: usize,
    name: [u8; 16],
    child: Option<usize>,
    gen: u64,
    stamp: u64,
}

static DENTRY: Mutex<Vec<DentrySlot>> = Mutex::new(Vec::new());
static DENTRY_GEN: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);
static DENTRY_CLOCK: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(1);
static DENTRY_HITS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static DENTRY_MISSES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

fn dentry_bump() {
    DENTRY_GEN.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
}

pub fn dentry_stats() -> (u64, u64, usize) {
    (
        DENTRY_HITS.load(core::sync::atomic::Ordering::Relaxed),
        DENTRY_MISSES.load(core::sync::atomic::Ordering::Relaxed),
        DENTRY.lock().len(),
    )
}

fn find_child_in(dir: usize, name: &[u8; 16]) -> Option<usize> {
    let gen = DENTRY_GEN.load(core::sync::atomic::Ordering::Relaxed);
    {
        let mut d = DENTRY.lock();
        if let Some(slot) = d
            .iter_mut()
            .find(|s| s.parent == dir && s.name == *name && s.gen == gen)
        {
            slot.stamp = DENTRY_CLOCK.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            DENTRY_HITS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            return slot.child;
        }
    }
    DENTRY_MISSES.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    let child = {
        let children = {
            let tree = TREE.lock();
            tree[dir].children.clone()
        };
        children.into_iter().find(|&c| {
            let tree = TREE.lock();
            tree[c].name == *name
        })
    };
    let mut d = DENTRY.lock();
    if d.len() >= DENTRY_SLOTS {
        let mut oldest = 0;
        for i in 1..d.len() {
            if d[i].stamp < d[oldest].stamp {
                oldest = i;
            }
        }
        d.remove(oldest);
    }
    d.push(DentrySlot {
        parent: dir,
        name: *name,
        child,
        gen,
        stamp: DENTRY_CLOCK.fetch_add(1, core::sync::atomic::Ordering::Relaxed),
    });
    child
}

fn split_parent(path: &[u8]) -> Option<(&[u8], &[u8])> {
    match path.iter().rposition(|&b| b == b'/') {
        Some(p) => Some((&path[..p], &path[p + 1..])),
        None => Some((&path[..0], path)),
    }
}

fn name_bytes16(name: &[u8]) -> Option<[u8; 16]> {
    if name.is_empty() || name.len() > 16 {
        return None;
    }
    let mut nb = [0u8; 16];
    nb[..name.len()].copy_from_slice(name);
    Some(nb)
}

fn create_node(parent: usize, name: &[u8; 16], kind: u8) -> Option<usize> {
    if find_child_in(parent, name).is_some() {
        if parent == 0 {
            log!("fs: create exists at root");
        }
        return None;
    }
    let (dir_start, sb) = {
        let tree = TREE.lock();
        if tree[parent].kind != KIND_DIR {
            return None;
        }
        (tree[parent].start, tree[parent].sb)
    };
    let new = match with_volume(sb, |v| v.alloc_cluster()) {
        Some(c) => c,
        None => {
            if sb == 0 {
                log!("fs: create alloc_cluster fail dev0");
            }
            return None;
        }
    };
    match kind {
        KIND_DIR => {
            let ok = with_volume(sb, |v| {
                v.init_dir(new) && v.dir_append(dir_start, *name, KIND_DIR, new, 0).is_some()
            });
            if !ok {
                if sb == 0 {
                    log!("fs: create dir write fail dev0");
                }
                return None;
            }
        }
        _ => {
            let zeros = [0u8; 512];
            let ok = with_volume(sb, |v| {
                v.write_cluster(new, &zeros)
                    && v.dir_append(dir_start, *name, KIND_FILE, new, 0).is_some()
            });
            if !ok {
                return None;
            }
        }
    }
    let mut tree = TREE.lock();
    tree.push(Node {
        name: *name,
        kind,
        sb,
        start: new,
        size: 0,
        parent,
        children: Vec::new(),
        freed: false,
        pseudo: 0,
        mounted: false,
    });
    let new_idx = tree.len() - 1;
    tree[parent].children.push(new_idx);
    dentry_bump();
    Some(new_idx)
}

pub fn node_kind(node: usize) -> u8 {
    TREE.lock().get(node).map(|n| n.kind).unwrap_or(KIND_DEAD)
}

pub fn node_dev(node: usize) -> Option<u8> {
    let sb = TREE.lock().get(node).map(|n| n.sb)?;
    Some(sb_dev(sb))
}

pub fn node_start(node: usize) -> Option<u32> {
    let tree = TREE.lock();
    tree.get(node).and_then(|n| {
        if n.kind == KIND_FILE || n.kind == KIND_FIFO || (n.kind == KIND_DEAD && !n.freed) {
            Some(n.start)
        } else {
            None
        }
    })
}

pub fn node_size(node: usize) -> u64 {
    TREE.lock().get(node).map(|n| n.size).unwrap_or(0)
}

fn sync_sizes(start: u32, sb: u16, size: u64) {
    {
        let mut tree = TREE.lock();
        for n in tree.iter_mut() {
            if n.sb == sb
                && n.start == start
                && (n.kind == KIND_FILE || (n.kind == KIND_DEAD && !n.freed))
            {
                n.size = size;
            }
        }
    }
    let entries: Vec<(usize, [u8; 16])> = TREE.lock()
        .iter()
        .filter(|n| n.sb == sb && n.start == start && n.kind == KIND_FILE)
        .map(|n| (n.parent, n.name))
        .collect();
    for (parent, name) in entries {
        let (dir_start, psb) = {
            let tree = TREE.lock();
            (tree[parent].start, tree[parent].sb)
        };
        with_volume(psb, |v| v.set_entry_size(dir_start, &name, size as u32));
    }
}

pub fn open(path: &[u8], flags: u64) -> Option<(usize, u8)> {
    let mode = flags & 3;
    let creat = flags & O_CREAT != 0;
    let rights = match mode {
        MODE_RDONLY => R_READ,
        MODE_WRONLY => R_WRITE,
        _ => R_READ | R_WRITE,
    };
    let (dir_path, name) = split_parent(path)?;
    let name_b = name_bytes16(name)?;
    let dir = resolve_dir(dir_path)?;
    match find_child_in(dir, &name_b) {
        Some(node) => {
            let ok = {
                let tree = TREE.lock();
                matches!(tree[node].kind, KIND_FILE | KIND_PSEUDO | KIND_FIFO)
            };
            if !ok {
                return None;
            }
            Some((node, rights))
        }
        None if creat => {
            let node = create_node(dir, &name_b, KIND_FILE)?;
            Some((node, rights))
        }
        None => None,
    }
}

pub fn mkdir(path: &[u8]) -> bool {
    match split_parent(path) {
        Some((dir_path, name)) => match name_bytes16(name) {
            Some(name_b) => match resolve_dir(dir_path) {
                Some(dir) => match create_node(dir, &name_b, KIND_DIR) {
                    Some(_) => true,
                    None => {
                        log!("fs: mkdir create fail {:?}", core::str::from_utf8(name).unwrap_or("?"));
                        false
                    }
                },
                None => {
                    log!("fs: mkdir resolve fail {:?}", core::str::from_utf8(dir_path).unwrap_or("?"));
                    false
                }
            },
            None => {
                log!("fs: mkdir name16 fail {:?}", core::str::from_utf8(name).unwrap_or("?"));
                false
            }
        },
        None => {
            log!("fs: mkdir split fail {:?}", core::str::from_utf8(path).unwrap_or("?"));
            false
        }
    }
}

fn read_file_clusters(start: u32, sb: u16, offset: u64, buf: &mut [u8]) -> u64 {
    if buf.is_empty() {
        return 0;
    }
    let first = (offset / 512) as usize;
    let clusters = match with_volume(sb, |v| v.chain(start)) {
        Some(c) => c,
        None => return u64::MAX,
    };
    if first >= clusters.len() {
        return 0;
    }
    let mut done = 0usize;
    let mut skip = (offset % 512) as usize;
    for c in clusters.into_iter().skip(first) {
        let mut data = [0u8; 512];
        if !with_volume(sb, |v| v.read_cluster(c, &mut data)) {
            return u64::MAX;
        }
        let chunk = &data[skip..];
        let n = (buf.len() - done).min(chunk.len());
        buf[done..done + n].copy_from_slice(&chunk[..n]);
        done += n;
        skip = 0;
        if done == buf.len() {
            break;
        }
    }
    done as u64
}

pub fn read_at(node: usize, offset: u64, buf: &mut [u8]) -> u64 {
    if buf.is_empty() {
        return 0;
    }
    {
        let pseudo = {
            let tree = TREE.lock();
            let n = &tree[node];
            if n.kind == KIND_PSEUDO {
                Some(n.pseudo as usize)
            } else {
                None
            }
        };
        if let Some(pi) = pseudo {
            if pi == PROC_IDX.load(core::sync::atomic::Ordering::Relaxed) {
                let pid = {
                    let tree = TREE.lock();
                    tree[node].size
                };
                let content = proc_status_text(pid);
                let len = content.len() as u64;
                if offset >= len {
                    return 0;
                }
                let start_i = offset as usize;
                let end = ((offset + buf.len() as u64).min(len)) as usize;
                buf[..end - start_i].copy_from_slice(&content[start_i..end]);
                return (end - start_i) as u64;
            }
            let content = PSEUDO.lock()[pi].generate();
            let len = content.len() as u64;
            if offset >= len {
                return 0;
            }
            let start_i = offset as usize;
            let end = ((offset + buf.len() as u64).min(len)) as usize;
            buf[..end - start_i].copy_from_slice(&content[start_i..end]);
            return (end - start_i) as u64;
        }
    }
    let (start, size, kind, sb, freed) = {
        let tree = TREE.lock();
        let n = &tree[node];
        (n.start, n.size, n.kind, n.sb, n.freed)
    };

    let zombie = kind == KIND_DEAD && !freed;
    if kind != KIND_FILE && !zombie {
        return u64::MAX;
    }
    if offset >= size {
        return 0;
    }
    let want = (size - offset).min(buf.len() as u64) as usize;
    read_file_clusters(start, sb, offset, &mut buf[..want])
}

pub fn write_at(node: usize, offset: u64, data: &[u8]) -> u64 {
    if data.is_empty() {
        return 0;
    }
    {
        let pseudo = {
            let tree = TREE.lock();
            let n = &tree[node];
            if n.kind == KIND_PSEUDO {
                Some(n.pseudo as usize)
            } else {
                None
            }
        };
        if let Some(pi) = pseudo {
            let pf = &PSEUDO.lock()[pi];
            if !pf.writable() {
                return u64::MAX;
            }
            pf.accept(data);
            return data.len() as u64;
        }
    }
    let (start, size, kind, sb, freed) = {
        let tree = TREE.lock();
        let n = &tree[node];
        (n.start, n.size, n.kind, n.sb, n.freed)
    };
    let zombie = kind == KIND_DEAD && !freed;
    if kind != KIND_FILE && !zombie {
        return u64::MAX;
    }
    let end = offset.saturating_add(data.len() as u64).max(size);
    let need = end.div_ceil(512) as usize;
    let mut clusters = match with_volume(sb, |v| v.chain(start)) {
        Some(c) => c,
        None => return u64::MAX,
    };
    while clusters.len() < need {
        let tail = match clusters.last() {
            Some(t) => *t,
            None => return u64::MAX,
        };
        let new = match with_volume(sb, |v| v.extend_chain(tail)) {
            Some(n) => n,
            None => return u64::MAX,
        };
        let zeros = [0u8; 512];
        if !with_volume(sb, |v| v.write_cluster(new, &zeros)) {
            return u64::MAX;
        }
        clusters.push(new);
    }
    let mut pos = 0usize;
    let mut ci = (offset / 512) as usize;
    let mut off_in = (offset % 512) as usize;
    while pos < data.len() {
        if ci >= clusters.len() {
            return u64::MAX;
        }
        let mut blk = [0u8; 512];
        if !with_volume(sb, |v| v.read_cluster(clusters[ci], &mut blk)) {
            return u64::MAX;
        }
        let n = (512 - off_in).min(data.len() - pos);
        blk[off_in..off_in + n].copy_from_slice(&data[pos..pos + n]);
        if !with_volume(sb, |v| v.write_cluster(clusters[ci], &blk)) {
            return u64::MAX;
        }
        pos += n;
        ci += 1;
        off_in = 0;
    }
    if end > size {
        sync_sizes(start, sb, end);
    }
    data.len() as u64
}

pub fn load(name: &[u8]) -> Option<Vec<u8>> {
    load_node(name).map(|(_, b)| b)
}

pub fn load_node(name: &[u8]) -> Option<(usize, Vec<u8>)> {
    let tree_len = TREE.lock().len();
    if tree_len == 0 {
        return None;
    }
    let dir = resolve_dir(b"bin")?;
    let node = find_child_in(dir, &name_bytes16(name)?)?;
    let size = {
        let tree = TREE.lock();
        if tree[node].kind != KIND_FILE {
            return None;
        }
        tree[node].size as usize
    };
    let mut buf = alloc::vec![0u8; size];
    let n = read_at(node, 0, &mut buf);
    if n == u64::MAX {
        return None;
    }
    buf.truncate(n as usize);
    Some((node, buf))
}

pub fn list(path: &[u8]) -> Option<Vec<(u8, [u8; 16])>> {
    let tree_len = TREE.lock().len();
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
    let tree_len = TREE.lock().len();
    if tree_len == 0 {
        return None;
    }
    let (dir_path, name) = split_parent(path)?;
    let name_b = name_bytes16(name)?;
    let dir = resolve_dir(dir_path)?;
    let node = find_child_in(dir, &name_b)?;
    let size = {
        let tree = TREE.lock();
        if tree[node].kind != KIND_FILE {
            return None;
        }
        tree[node].size as usize
    };
    let mut buf = alloc::vec![0u8; size];
    let n = read_at(node, 0, &mut buf);
    if n == u64::MAX {
        return None;
    }
    buf.truncate(n as usize);
    Some(buf)
}
