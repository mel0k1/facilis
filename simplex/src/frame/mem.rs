use alloc::vec::Vec;
use bootloader_api::info::{MemoryRegion, MemoryRegionKind};
use spin::Mutex;
use x86_64::registers::control::{Cr3, Cr3Flags};
use x86_64::structures::paging::page_table::PageTableEntry;
use x86_64::structures::paging::{
    FrameAllocator, Page, PageTable, PageTableFlags, PhysFrame, Size4KiB,
};
use x86_64::{PhysAddr, VirtAddr};

use super::lk::Lk;
use super::tables;

// the kernel heap guarded by our own lk instead of the allocator's
// internal spin mutex: lk has the stuck-lock dump (raw uart, holder tid),
// the crate's internal lock would spin forever silently
#[global_allocator]
static HEAP: KernelAlloc = KernelAlloc;

static HEAP_LOCK: Lk<linked_list_allocator::Heap> = Lk::new(
    linked_list_allocator::Heap::empty(),
    "HEAP",
);

struct KernelAlloc;

unsafe impl core::alloc::GlobalAlloc for KernelAlloc {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        match HEAP_LOCK.lock().allocate_first_fit(layout) {
            Ok(p) => p.as_ptr(),
            Err(_) => core::ptr::null_mut(),
        }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: core::alloc::Layout) {
        if !ptr.is_null() {
            let _ = HEAP_LOCK
                .lock()
                .deallocate(core::ptr::NonNull::new_unchecked(ptr), layout);
        }
    }
}

pub static FRAMES: Mutex<Frames> = Mutex::new(Frames::empty());

static mut BUMP_LOG: [u64; 4096] = [0; 4096];
static BUMP_N: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

const HEAP_BASE: u64 = 0xFFFF_9000_0000_0000;
const HEAP_PAGES: u64 = 1024;

#[derive(Clone, Copy, PartialEq)]
enum AllocMode {
    Bump,
    Bitmap,
}

pub struct Frames {
    regions: &'static [MemoryRegion],
    mode: AllocMode,
    bitmap: Vec<u64>,
    refs: Vec<u32>,
    total_frames: u64,
    used_frames: u64,
    free_frames: u64,
    hint: usize,
    bump_next: u64,
    bump_end: u64,
    bump_idx: usize,
}

impl Frames {
    pub const fn empty() -> Self {
        Frames {
            regions: &[],
            mode: AllocMode::Bump,
            bitmap: Vec::new(),
            refs: Vec::new(),
            total_frames: 0,
            used_frames: 0,
            free_frames: 0,
            hint: 0,
            bump_next: 0,
            bump_end: 0,
            bump_idx: 0,
        }
    }

    pub fn fill(&mut self, regions: &'static [MemoryRegion]) {
        self.regions = regions;
        self.bump_idx = 0;
        self.bump_next = 0;
        self.bump_end = 0;
        self.refill();
    }

    fn refill(&mut self) {
        while self.bump_idx < self.regions.len() {
            let r = &self.regions[self.bump_idx];
            self.bump_idx += 1;
            if r.kind != MemoryRegionKind::Usable {
                continue;
            }
            let (start, end) = (r.start, r.end);
            let aligned = (start + 0xFFF) & !0xFFF;
            if aligned < end {
                self.bump_next = aligned;
                self.bump_end = end & !0xFFF;
                return;
            }
        }
        self.bump_next = 0;
        self.bump_end = 0;
    }

    fn bump_alloc(&mut self) -> Option<PhysFrame<Size4KiB>> {
        if self.bump_next >= self.bump_end {
            self.refill();
        }
        if self.bump_next >= self.bump_end {
            return None;
        }
        let addr = self.bump_next;
        self.bump_next += 4096;
        let n = BUMP_N.load(core::sync::atomic::Ordering::Relaxed);
        if n < 4096 {
            unsafe {
                (core::ptr::addr_of_mut!(BUMP_LOG) as *mut u64)
                    .add(n as usize)
                    .write(addr);
            }
            BUMP_N.store(n + 1, core::sync::atomic::Ordering::Relaxed);
        }
        Some(PhysFrame::containing_address(PhysAddr::new(addr)))
    }

    fn scan(&mut self) -> Option<u64> {
        let words = self.bitmap.len();
        if words == 0 {
            return None;
        }
        let mut w = self.hint % words;
        for _ in 0..words {
            let word = self.bitmap[w];
            if word != u64::MAX {
                let bit = word.trailing_ones() as usize;
                self.bitmap[w] |= 1u64 << bit;
                self.hint = w;
                let idx = (w * 64 + bit) as u64;
                self.mark_refs(idx);
                self.used_frames += 1;
                self.free_frames -= 1;
                return Some(idx);
            }
            w = (w + 1) % words;
            self.hint = w;
        }
        None
    }

    fn mark_refs(&mut self, idx: u64) {
        let i = idx as usize;
        if i < self.refs.len() {
            self.refs[i] = 1;
        }
    }

    pub fn refc(&self, frame: PhysFrame<Size4KiB>) -> u32 {
        let idx = (frame.start_address().as_u64() / 4096) as usize;
        if idx < self.refs.len() {
            self.refs[idx]
        } else {
            1
        }
    }

    pub fn share(&mut self, frame: PhysFrame<Size4KiB>) {
        if self.mode != AllocMode::Bitmap {
            return;
        }
        let idx = (frame.start_address().as_u64() / 4096) as usize;
        if idx < self.refs.len() {
            self.refs[idx] += 1;
        }
    }

    pub fn alloc(&mut self) -> Option<PhysFrame<Size4KiB>> {
        match self.mode {
            AllocMode::Bump => self.bump_alloc(),
            AllocMode::Bitmap => {
                let idx = self.scan()?;
                Some(PhysFrame::containing_address(PhysAddr::new(idx * 4096)))
            }
        }
    }

    // physically contiguous block of frames for DMA buffers (NIC rings and
    // packet buffers must not straddle a physical page boundary)
    pub fn alloc_contig(&mut self, count: u64) -> Option<u64> {
        if count == 0 {
            return None;
        }
        let want = count * 4096;
        if self.mode == AllocMode::Bump {
            if self.bump_next + want <= self.bump_end {
                let base = self.bump_next;
                self.bump_next += want;
                return Some(base);
            }
            self.refill();
            if self.bump_next + want <= self.bump_end {
                let base = self.bump_next;
                self.bump_next += want;
                return Some(base);
            }
            return None;
        }
        let total = self.bitmap.len() * 64;
        let need = count as usize;
        let mut run = 0usize;
        let mut start = 0usize;
        let mut idx = 0usize;
        while idx < total {
            let used = self.bitmap[idx / 64] >> (idx % 64) & 1 == 1;
            if !used {
                if run == 0 {
                    start = idx;
                }
                run += 1;
                if run == need {
                    for i in 0..need {
                        let i2 = start + i;
                        self.bitmap[i2 / 64] |= 1u64 << (i2 % 64);
                        self.mark_refs(i2 as u64);
                    }
                    self.used_frames += need as u64;
                    self.free_frames -= need as u64;
                    self.hint = (start / 64) % self.bitmap.len();
                    // frame index -> physical address, same contract as the
                    // bump path
                    return Some(start as u64 * 4096);
                }
            } else {
                run = 0;
            }
            idx += 1;
        }
        None
    }

    pub fn release(&mut self, frame: PhysFrame<Size4KiB>) {
        if self.mode != AllocMode::Bitmap {
            return;
        }

        let idx = (frame.start_address().as_u64() / 4096) as usize;
        let w = idx / 64;
        let bit = idx % 64;
        let mask = 1u64 << bit;
        if self.bitmap[w] & mask == 0 {
            super::halt("double frame free");
        }
        if idx < self.refs.len() && self.refs[idx] > 1 {
            self.refs[idx] -= 1;
            return;
        }
        if idx < self.refs.len() {
            self.refs[idx] = 0;
        }
        self.bitmap[w] &= !mask;
        if w < self.hint {
            self.hint = w;
        }
        self.used_frames -= 1;
        self.free_frames += 1;
    }

    pub fn reserve(&mut self, start: u64, count: u64) {
        for i in 0..count {
            let idx = (start / 4096 + i) as usize;
            let w = idx / 64;
            let bit = idx % 64;
            if self.bitmap[w] & (1u64 << bit) == 0 {
                self.bitmap[w] |= 1u64 << bit;
                self.used_frames += 1;
                self.free_frames -= 1;
            }
        }
    }

    pub fn init_bitmap(&mut self) {
        if self.mode == AllocMode::Bitmap {
            return;
        }
        let mut max_end = 0u64;
        for r in self.regions {
            if r.kind == MemoryRegionKind::Usable && r.end > max_end {
                max_end = r.end;
            }
        }
        let total = (max_end & !0xFFF) / 4096;
        let words = ((total as usize) + 63) / 64;
        let mut bitmap = alloc::vec![u64::MAX; words];
        let mut free = 0u64;
        for r in self.regions {
            if r.kind != MemoryRegionKind::Usable {
                continue;
            }
            let first = (((r.start + 0xFFF) & !0xFFF) / 4096) as usize;
            let last = ((r.end & !0xFFF) / 4096) as usize;
            for idx in first..last {
                bitmap[idx / 64] &= !(1u64 << (idx % 64));
                free += 1;
            }
        }
        let n = BUMP_N.load(core::sync::atomic::Ordering::Relaxed);
        for i in 0..n {
            let addr =
                unsafe { (core::ptr::addr_of!(BUMP_LOG) as *const u64).add(i as usize).read() };
            let idx = (addr / 4096) as usize;
            if bitmap[idx / 64] & (1u64 << (idx % 64)) != 0 {
                crate::log!("bump frame {:#x} idx {} n {}", addr, idx, n);
                super::halt("bump frame outside usable regions");
            }
            bitmap[idx / 64] |= 1u64 << (idx % 64);
            free -= 1;
        }
        let mut refs = alloc::vec![0u32; words * 64];
        for w in 0..words {
            let mut word = bitmap[w];
            while word != 0 {
                let bit = word.trailing_zeros() as usize;
                refs[w * 64 + bit] = 1;
                word &= !(1u64 << bit);
            }
        }
        self.bitmap = bitmap;
        self.refs = refs;
        self.total_frames = total;
        self.free_frames = free;
        self.used_frames = total - free;
        self.hint = 0;
        self.mode = AllocMode::Bitmap;
    }
}

unsafe impl FrameAllocator<Size4KiB> for Frames {
    fn allocate_frame(&mut self) -> Option<PhysFrame<Size4KiB>> {
        self.alloc()
    }
}

pub fn frames_init(regions: &'static [MemoryRegion]) {
    FRAMES.lock().fill(regions);
}

pub fn reserve_frames(start: u64, count: u64) {
    FRAMES.lock().reserve(start, count)
}

pub fn frames_bitmap_init() {
    FRAMES.lock().init_bitmap();
}

// mark every frame currently backing a page table in the active root as
// allocated. under UEFI the bootloader's tables live in memory the frame
// map reports as free: reusing them (for DMA buffers, user frames, ...)
// silently corrupts kernel address space. the BIOS path hides this because
// its tables land in a reserved region.
pub fn reserve_page_tables() {
    let (p4, _) = Cr3::read();
    let mut marked = 0u64;
    {
        let mut fa = FRAMES.lock();
        fa.reserve(p4.start_address().as_u64(), 1);
        marked += 1;
        // low legacy page: AP startup trampoline and real-mode leftovers
        fa.reserve(0, 256);
        let p4t = tables::ptable(p4.start_address());
        for i in 0..512 {
            let e = &p4t[i];
            if !present(e) {
                continue;
            }
            let p3a = e.addr().as_u64();
            fa.reserve(p3a, 1);
            marked += 1;
            let p3t = tables::ptable(PhysAddr::new(p3a));
            for j in 0..512 {
                let e3 = &p3t[j];
                if !present(e3) || e3.flags().contains(PageTableFlags::HUGE_PAGE) {
                    continue;
                }
                let p2a = e3.addr().as_u64();
                fa.reserve(p2a, 1);
                marked += 1;
                let p2t = tables::ptable(PhysAddr::new(p2a));
                for k in 0..512 {
                    let e2 = &p2t[k];
                    if !present(e2) || e2.flags().contains(PageTableFlags::HUGE_PAGE) {
                        continue;
                    }
                    fa.reserve(e2.addr().as_u64(), 1);
                    marked += 1;
                }
            }
        }
    }
    crate::log!("ptables: {} table frames reserved", marked);
}

pub fn alloc_frame() -> Option<PhysFrame<Size4KiB>> {
    FRAMES.lock().alloc()
}

pub fn frame_stats() -> (u64, u64) {
    let f = FRAMES.lock();
    (f.total_frames, f.free_frames)
}

pub fn heap_init() {
    let mut fa = FRAMES.lock();
    let (p4, _) = Cr3::read();
    let flags = PageTableFlags::PRESENT | PageTableFlags::WRITABLE | PageTableFlags::NO_EXECUTE;
    for i in 0..HEAP_PAGES {
        let page = Page::containing_address(VirtAddr::new(HEAP_BASE + i * 4096));
        let frame = fa.alloc().expect("out of frames for heap");
        tables::map_at(p4, page, frame, false, flags, &mut *fa);
    }
    unsafe {
        HEAP_LOCK
            .lock()
            .init(HEAP_BASE as *mut u8, (HEAP_PAGES * 4096) as usize)
    };
}

pub struct AddressSpace {
    pub p4: PhysFrame<Size4KiB>,
}

const KERNEL_P4_INDEX: usize = 0;

static ROOT: Mutex<Option<PhysFrame<Size4KiB>>> = Mutex::new(None);

impl AddressSpace {
    pub fn new() -> Self {
        let p4 = alloc_frame().expect("out of frames for address space");
        let t = tables::ptable(p4.start_address());
        unsafe { core::ptr::write_bytes(t as *mut PageTable, 0, 1) };
        let (cur, _) = Cr3::read();
        let mut root = ROOT.lock();
        let base = match *root {
            Some(f) => f,
            None => {
                *root = Some(cur);
                cur
            }
        };
        drop(root);
        let base_t = tables::ptable(base.start_address());
        for i in 0..512 {
            let bi = super::boot_info_p4_index();
            if i == KERNEL_P4_INDEX
                || i == tables::offset_index()
                || i as u64 == bi
                || i as u64 == crate::FB_P4_INDEX.load(core::sync::atomic::Ordering::Relaxed)
                || i >= 256
            {
                t[i].set_addr(
                    base_t[i].addr(),
                    base_t[i].flags() | PageTableFlags::USER_ACCESSIBLE,
                );
            }
        }
        let k3t = tables::ptable(base_t[KERNEL_P4_INDEX].addr());
        let p3 = alloc_frame().expect("out of frames for address space");
        let t3 = tables::ptable(p3.start_address());
        unsafe { core::ptr::write_bytes(t3 as *mut PageTable, 0, 1) };
        let p2 = alloc_frame().expect("out of frames for address space");
        let t2 = tables::ptable(p2.start_address());
        unsafe { core::ptr::write_bytes(t2 as *mut PageTable, 0, 1) };
        let img = ((crate::kernel_run as usize as u64) >> 21) as usize & 0x1FF;
        let k2t = tables::ptable(k3t[0].addr());
        t2[img].set_addr(k2t[img].addr(), k2t[img].flags());
        t3[0].set_addr(
            p2.start_address(),
            k3t[0].flags() | PageTableFlags::USER_ACCESSIBLE,
        );
        t[KERNEL_P4_INDEX].set_addr(
            p3.start_address(),
            base_t[KERNEL_P4_INDEX].flags() | PageTableFlags::USER_ACCESSIBLE,
        );
        AddressSpace { p4 }
    }

    pub fn map_page(
        &self,
        page: Page<Size4KiB>,
        frame: PhysFrame<Size4KiB>,
        exec: bool,
    ) {
        let mut flags = PageTableFlags::PRESENT
            | PageTableFlags::WRITABLE
            | PageTableFlags::USER_ACCESSIBLE;
        if !exec {
            flags |= PageTableFlags::NO_EXECUTE;
        }
        let mut fa = FRAMES.lock();
        tables::map_at(self.p4, page, frame, true, flags, &mut *fa);
    }
}

pub fn map_user_page(p4: PhysFrame<Size4KiB>, page: Page<Size4KiB>, frame: PhysFrame<Size4KiB>) {
    let flags = PageTableFlags::PRESENT
        | PageTableFlags::WRITABLE
        | PageTableFlags::USER_ACCESSIBLE
        | PageTableFlags::NO_EXECUTE;
    {
        let mut fa = FRAMES.lock();
        tables::map_at(p4, page, frame, true, flags, &mut *fa);
    }
    x86_64::instructions::tlb::flush(page.start_address());
}

pub fn user_mapped(p4: PhysFrame<Size4KiB>, page: Page<Size4KiB>) -> bool {
    let t4 = tables::ptable(p4.start_address());
    let e4 = &t4[page.p4_index()];
    if !present(e4) {
        return false;
    }
    let t3 = tables::ptable(entry_frame(e4).start_address());
    let e3 = &t3[page.p3_index()];
    if !present(e3) {
        return false;
    }
    let t2 = tables::ptable(entry_frame(e3).start_address());
    let e2 = &t2[page.p2_index()];
    if !present(e2) {
        return false;
    }
    let t1 = tables::ptable(entry_frame(e2).start_address());
    let e1 = &t1[page.p1_index()];
    present(e1) && e1.flags().contains(PageTableFlags::USER_ACCESSIBLE)
}

pub fn unmap_user_page(
    p4: PhysFrame<Size4KiB>,
    page: Page<Size4KiB>,
) -> Option<PhysFrame<Size4KiB>> {
    let t4 = tables::ptable(p4.start_address());
    let e4 = &t4[page.p4_index()];
    if !present(e4) {
        return None;
    }
    let t3 = tables::ptable(entry_frame(e4).start_address());
    let e3 = &t3[page.p3_index()];
    if !present(e3) {
        return None;
    }
    let t2 = tables::ptable(entry_frame(e3).start_address());
    let e2 = &t2[page.p2_index()];
    if !present(e2) {
        return None;
    }
    let t1 = tables::ptable(entry_frame(e2).start_address());
    let e1 = &t1[page.p1_index()];
    if !present(e1) {
        return None;
    }
    if !e1.flags().contains(PageTableFlags::USER_ACCESSIBLE) {
        return None;
    }
    let frame = entry_frame(e1);
    t1[page.p1_index()].set_unused();
    x86_64::instructions::tlb::flush(page.start_address());
    Some(frame)
}

pub fn release_frame(f: PhysFrame<Size4KiB>) {
    FRAMES.lock().release(f);
}

pub fn prot_page_flags(prot: u64) -> PageTableFlags {
    let mut f = PageTableFlags::PRESENT
        | PageTableFlags::USER_ACCESSIBLE
        | PageTableFlags::NO_EXECUTE;
    if prot & 2 != 0 {
        f.insert(PageTableFlags::WRITABLE);
    }
    if prot & 4 != 0 {
        f.remove(PageTableFlags::NO_EXECUTE);
    }
    f
}

pub fn map_user_page_flags(
    p4: PhysFrame<Size4KiB>,
    page: Page<Size4KiB>,
    frame: PhysFrame<Size4KiB>,
    flags: PageTableFlags,
) {
    {
        let mut fa = FRAMES.lock();
        tables::map_at(p4, page, frame, true, flags, &mut *fa);
    }
    x86_64::instructions::tlb::flush(page.start_address());
}

pub fn mprotect_user_page(p4: PhysFrame<Size4KiB>, page: Page<Size4KiB>, prot: u64) -> bool {
    let t4 = tables::ptable(p4.start_address());
    let e4 = &t4[page.p4_index()];
    if !present(e4) {
        return false;
    }
    let t3 = tables::ptable(entry_frame(e4).start_address());
    let e3 = &t3[page.p3_index()];
    if !present(e3) {
        return false;
    }
    let t2 = tables::ptable(entry_frame(e3).start_address());
    let e2 = &t2[page.p2_index()];
    if !present(e2) {
        return false;
    }
    let t1 = tables::ptable(entry_frame(e2).start_address());
    let e1 = &mut t1[page.p1_index()];
    if !present(e1) {
        return false;
    }
    if !e1.flags().contains(PageTableFlags::USER_ACCESSIBLE) {
        return false;
    }
    e1.set_flags(prot_page_flags(prot));
    x86_64::instructions::tlb::flush(page.start_address());
    true
}

pub fn base_cr3() -> Option<PhysFrame<Size4KiB>> {
    *ROOT.lock()
}

pub fn destroy_space(p4: PhysFrame<Size4KiB>) {
    let base = match base_cr3() {
        Some(b) => b,
        None => return,
    };
    if base != p4 {
        unsafe { Cr3::write(base, Cr3Flags::empty()) };
    }
    let shared = |i: usize| {
        i == tables::offset_index()
            || i as u64 == super::boot_info_p4_index()
            || i as u64 == crate::FB_P4_INDEX.load(core::sync::atomic::Ordering::Relaxed)
            || i >= 256
    };
    let img = ((crate::kernel_run as usize as u64) >> 21) as usize & 0x1FF;
    let mut fr = FRAMES.lock();
    let t4 = tables::ptable(p4.start_address());
    for i in 0..512 {
        if shared(i) || !present(&t4[i]) {
            continue;
        }
        let p3f = entry_frame(&t4[i]);
        let t3 = tables::ptable(p3f.start_address());
        for j in 0..512 {
            if !present(&t3[j]) {
                continue;
            }
            let p2f = entry_frame(&t3[j]);
            let t2 = tables::ptable(p2f.start_address());
            for k in 0..512 {
                if !present(&t2[k]) {
                    continue;
                }
                if i == 0 && j == 0 && k == img {
                    continue;
                }
                let p1f = entry_frame(&t2[k]);
                let t1 = tables::ptable(p1f.start_address());
                for m in 0..512 {
                    if present(&t1[m]) {
                        fr.release(entry_frame(&t1[m]));
                    }
                }
                fr.release(p1f);
            }
            fr.release(p2f);
        }
        fr.release(p3f);
    }
    fr.release(p4);
}

fn present(entry: &PageTableEntry) -> bool {
    entry.flags().contains(PageTableFlags::PRESENT)
}

fn entry_frame(entry: &PageTableEntry) -> PhysFrame<Size4KiB> {
    PhysFrame::containing_address(entry.addr())
}

pub fn user_read(virt: u64, len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    if out.try_reserve_exact(len).is_err() {
        return None;
    }
    let mut addr = virt;
    let mut left = len as u64;
    while left > 0 {
        let page_off = addr & 0xFFF;
        let n = (4096 - page_off).min(left);
        let v = VirtAddr::try_new(addr).ok()?;
        let (phys, flags) = match tables::translate(v) {
            Some(t) => t,
            None => return None,
        };
        if !flags.contains(PageTableFlags::USER_ACCESSIBLE) {
            return None;
        }
        let p = tables::phys_to_virt(phys).as_u64() as *const u8;
        out.extend_from_slice(unsafe { core::slice::from_raw_parts(p, n as usize) });
        addr = addr.wrapping_add(n);
        left -= n;
    }
    Some(out)
}

pub fn user_read_in(p4: PhysFrame<Size4KiB>, virt: u64, len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    if out.try_reserve_exact(len).is_err() {
        return None;
    }
    let mut addr = virt;
    let mut left = len as u64;
    while left > 0 {
        let page_off = addr & 0xFFF;
        let n = (4096 - page_off).min(left);
        let v = VirtAddr::try_new(addr).ok()?;
        let (phys, flags) = tables::translate_at(p4, v)?;
        if !flags.contains(PageTableFlags::USER_ACCESSIBLE) {
            return None;
        }
        let p = tables::phys_to_virt(phys).as_u64() as *const u8;
        out.extend_from_slice(unsafe { core::slice::from_raw_parts(p, n as usize) });
        addr = addr.wrapping_add(n);
        left -= n;
    }
    Some(out)
}

pub fn user_write(virt: u64, bytes: &[u8]) -> Option<usize> {
    let mut addr = virt;
    let mut done = 0usize;
    while done < bytes.len() {
        let page_off = addr & 0xFFF;
        let n = (4096 - page_off).min((bytes.len() - done) as u64);
        let v = VirtAddr::try_new(addr).ok()?;
        let (mut phys, flags) = tables::translate(v)?;
        if !flags.contains(PageTableFlags::USER_ACCESSIBLE) {
            return None;
        }
        if flags.contains(PageTableFlags::BIT_9) {
            if !cow_resolve(v.as_u64()) {
                return None;
            }
            match tables::translate(v) {
                Some((np, _)) => phys = np,
                None => return None,
            }
        }
        let p = tables::phys_to_virt(phys).as_u64() as *mut u8;
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr().add(done), p, n as usize);
        }
        addr = addr.wrapping_add(n);
        done += n as usize;
    }
    Some(done)
}

pub fn user_write_in(
    p4: PhysFrame<Size4KiB>,
    virt: u64,
    bytes: &[u8],
) -> Option<usize> {
    let mut addr = virt;
    let mut done = 0usize;
    while done < bytes.len() {
        let page_off = addr & 0xFFF;
        let n = (4096 - page_off).min((bytes.len() - done) as u64);
        let v = VirtAddr::try_new(addr).ok()?;
        let (mut phys, flags) = tables::translate_at(p4, v)?;
        if !flags.contains(PageTableFlags::USER_ACCESSIBLE) {
            return None;
        }
        if flags.contains(PageTableFlags::BIT_9) {
            if !cow_resolve_at(p4, v.as_u64()) {
                return None;
            }
            match tables::translate_at(p4, v) {
                Some((np, _)) => phys = np,
                None => return None,
            }
        }
        let p = tables::phys_to_virt(phys).as_u64() as *mut u8;
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr().add(done), p, n as usize);
        }
        addr = addr.wrapping_add(n);
        done += n as usize;
    }
    Some(done)
}

pub fn switch_cr3(f: PhysFrame<Size4KiB>) {
    crate::frame::smp::note_cr3(f);
    unsafe { Cr3::write(f, Cr3Flags::empty()) };
}

pub fn zero_frame(f: PhysFrame<Size4KiB>) {
    let p = tables::phys_to_virt(f.start_address()).as_u64() as *mut u8;
    unsafe { core::ptr::write_bytes(p, 0, 4096) };
}

pub fn write_frame(f: PhysFrame<Size4KiB>, off: usize, bytes: &[u8]) {
    let p = tables::phys_to_virt(f.start_address()).as_u64() as *mut u8;
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), p.add(off), bytes.len()) };
}

fn user_shared(i: usize) -> bool {
    i == tables::offset_index()
        || i as u64 == super::boot_info_p4_index()
        || i as u64 == crate::FB_P4_INDEX.load(core::sync::atomic::Ordering::Relaxed)
        || i >= 256
}

pub fn fork_space(p4: PhysFrame<Size4KiB>, shared: &[(u64, u64)]) -> Option<PhysFrame<Size4KiB>> {
    let img = ((crate::kernel_run as usize as u64) >> 21) as usize & 0x1FF;
    let mut fa = FRAMES.lock();
    let new_p4 = fa.alloc()?;
    unsafe { core::ptr::write_bytes(tables::ptable(new_p4.start_address()) as *mut PageTable, 0, 1) };
    let t4 = tables::ptable(p4.start_address());
    let n4 = tables::ptable(new_p4.start_address());
    for i in 0..512 {
        if user_shared(i) {
            if present(&t4[i]) {
                n4[i].set_addr(t4[i].addr(), t4[i].flags());
            }
            continue;
        }
        if !present(&t4[i]) {
            continue;
        }
        let p3f = entry_frame(&t4[i]);
        let new_p3 = fa.alloc()?;
        unsafe { core::ptr::write_bytes(tables::ptable(new_p3.start_address()) as *mut PageTable, 0, 1) };
        let t3 = tables::ptable(p3f.start_address());
        let n3 = tables::ptable(new_p3.start_address());
        for j in 0..512 {
            if !present(&t3[j]) {
                continue;
            }
            let p2f = entry_frame(&t3[j]);
            let new_p2 = fa.alloc()?;
            unsafe { core::ptr::write_bytes(tables::ptable(new_p2.start_address()) as *mut PageTable, 0, 1) };
            let t2 = tables::ptable(p2f.start_address());
            let n2 = tables::ptable(new_p2.start_address());
            for k in 0..512 {
                if !present(&t2[k]) {
                    continue;
                }
                if i == 0 && j == 0 && k == img {
                    n2[k].set_addr(t2[k].addr(), t2[k].flags());
                    continue;
                }
                let p1f = entry_frame(&t2[k]);
                let t1 = tables::ptable(p1f.start_address());
                for m in 0..512 {
                    if !present(&t1[m]) {
                        continue;
                    }
                    if !t1[m].flags().contains(PageTableFlags::USER_ACCESSIBLE) {
                        continue;
                    }
                    let f = entry_frame(&t1[m]);
                    fa.share(f);
                    let va = ((i as u64) << 39)
                        | ((j as u64) << 30)
                        | ((k as u64) << 21)
                        | ((m as u64) << 12);
                    let is_shared = shared
                        .iter()
                        .any(|(lo, hi)| va >= *lo && va < *hi);
                    let mut flags = t1[m].flags();
                    if flags.contains(PageTableFlags::WRITABLE) && !is_shared {
                        flags.remove(PageTableFlags::WRITABLE);
                        flags.insert(PageTableFlags::BIT_9);
                    }
                    t1[m].set_flags(flags);
                }
                let new_p1 = fa.alloc()?;
                let n1 = tables::ptable(new_p1.start_address());
                for m in 0..512 {
                    n1[m].set_addr(t1[m].addr(), t1[m].flags());
                }
                n2[k].set_addr(new_p1.start_address(), t2[k].flags());
            }
            n3[j].set_addr(new_p2.start_address(), t3[j].flags());
        }
        n4[i].set_addr(new_p3.start_address(), t4[i].flags());
    }
    Some(new_p4)
}

pub fn cow_resolve(virt: u64) -> bool {
    let (cur, _) = Cr3::read();
    cow_resolve_at(cur, virt)
}

pub fn cow_resolve_at(p4: PhysFrame<Size4KiB>, virt: u64) -> bool {
    let (cur, _) = Cr3::read();
    let page = Page::<Size4KiB>::containing_address(VirtAddr::new(virt));
    let t4 = tables::ptable(p4.start_address());
    let e4 = &t4[page.p4_index()];
    if !present(e4) {
        return false;
    }
    let t3 = tables::ptable(entry_frame(e4).start_address());
    let e3 = &t3[page.p3_index()];
    if !present(e3) || e3.flags().contains(PageTableFlags::HUGE_PAGE) {
        return false;
    }
    let t2 = tables::ptable(entry_frame(e3).start_address());
    let e2 = &t2[page.p2_index()];
    if !present(e2) || e2.flags().contains(PageTableFlags::HUGE_PAGE) {
        return false;
    }
    let p1 = tables::ptable(entry_frame(e2).start_address());
    let e1 = &mut p1[page.p1_index()];
    if !present(e1) {
        return false;
    }
    let flags = e1.flags();
    if !flags.contains(PageTableFlags::BIT_9) {
        return false;
    }
    let old = entry_frame(e1);
    let mut new_flags = flags;
    new_flags.remove(PageTableFlags::BIT_9);
    let mut fa = FRAMES.lock();
    if fa.refc(old) > 1 {
        let nf = match fa.alloc() {
            Some(f) => f,
            None => return false,
        };
        let src = tables::phys_to_virt(old.start_address()).as_u64() as *const u8;
        let dst = tables::phys_to_virt(nf.start_address()).as_u64() as *mut u8;
        unsafe { core::ptr::copy_nonoverlapping(src, dst, 4096) };
        fa.release(old);
        new_flags.insert(PageTableFlags::WRITABLE);
        e1.set_addr(nf.start_address(), new_flags);
    } else {
        new_flags.insert(PageTableFlags::WRITABLE);
        e1.set_flags(new_flags);
    }
    drop(fa);
    if cur.start_address() == p4.start_address() {
        x86_64::instructions::tlb::flush(page.start_address());
    } else {
        // the flip touched another task's tables: whichever cpu still runs
        // that space keeps stale translations until an IPI reloads its cr3.
        crate::frame::smp::shootdown(p4);
    }
    true
}
