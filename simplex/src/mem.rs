use alloc::vec::Vec;
use bootloader_api::info::{MemoryRegion, MemoryRegionKind};
use linked_list_allocator::LockedHeap;
use spin::Mutex;
use x86_64::registers::control::Cr3;
use x86_64::structures::paging::{
    FrameAllocator, Page, PageTable, PageTableFlags, PhysFrame, Size4KiB,
};
use x86_64::{PhysAddr, VirtAddr};

use crate::frame::tables;

#[global_allocator]
static HEAP: LockedHeap = LockedHeap::empty();

pub static FRAMES: Mutex<Frames> = Mutex::new(Frames::empty());

const HEAP_BASE: u64 = 0xFFFF_9000_0000_0000;
const HEAP_PAGES: u64 = 1024;

pub struct Frames {
    regions: &'static [MemoryRegion],
    idx: usize,
    next: u64,
    end: u64,
}

impl Frames {
    pub const fn empty() -> Self {
        Frames {
            regions: &[],
            idx: 0,
            next: 0,
            end: 0,
        }
    }

    pub fn fill(&mut self, regions: &'static [MemoryRegion]) {
        self.regions = regions;
        self.idx = 0;
        self.next = 0;
        self.end = 0;
        self.refill();
    }

    fn refill(&mut self) {
        while self.idx < self.regions.len() {
            let r = &self.regions[self.idx];
            self.idx += 1;
            if r.kind != MemoryRegionKind::Usable {
                continue;
            }
            let (start, end) = (r.start, r.end);
            let aligned = (start + 0xFFF) & !0xFFF;
            if aligned < end {
                self.next = aligned;
                self.end = end & !0xFFF;
                return;
            }
        }
        self.next = 0;
        self.end = 0;
    }

    pub fn alloc(&mut self) -> Option<PhysFrame<Size4KiB>> {
        if self.next >= self.end {
            self.refill();
        }
        if self.next >= self.end {
            return None;
        }
        let f = PhysFrame::containing_address(PhysAddr::new(self.next));
        self.next += 4096;
        Some(f)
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

pub fn alloc_frame() -> Option<PhysFrame<Size4KiB>> {
    FRAMES.lock().alloc()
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
        HEAP.lock()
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
            let bi = crate::frame::boot_info_p4_index();
            if i == KERNEL_P4_INDEX
                || i == tables::offset_index()
                || i as u64 == bi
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

pub fn user_read(virt: VirtAddr, len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(len);
    let mut addr = virt.as_u64();
    let mut left = len as u64;
    while left > 0 {
        let page_off = addr & 0xFFF;
        let n = (4096 - page_off).min(left);
        let (phys, flags) = tables::translate(VirtAddr::new(addr))?;
        if !flags.contains(PageTableFlags::USER_ACCESSIBLE) {
            return None;
        }
        let p = tables::phys_to_virt(phys).as_u64() as *const u8;
        out.extend_from_slice(unsafe { core::slice::from_raw_parts(p, n as usize) });
        addr += n;
        left -= n;
    }
    Some(out)
}

pub fn user_read_in(p4: PhysFrame<Size4KiB>, virt: VirtAddr, len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(len);
    let mut addr = virt.as_u64();
    let mut left = len as u64;
    while left > 0 {
        let page_off = addr & 0xFFF;
        let n = (4096 - page_off).min(left);
        let (phys, flags) = tables::translate_at(p4, VirtAddr::new(addr))?;
        if !flags.contains(PageTableFlags::USER_ACCESSIBLE) {
            return None;
        }
        let p = tables::phys_to_virt(phys).as_u64() as *const u8;
        out.extend_from_slice(unsafe { core::slice::from_raw_parts(p, n as usize) });
        addr += n;
        left -= n;
    }
    Some(out)
}

pub fn user_write(virt: VirtAddr, bytes: &[u8]) -> Option<usize> {
    let mut addr = virt.as_u64();
    let mut done = 0usize;
    while done < bytes.len() {
        let page_off = addr & 0xFFF;
        let n = (4096 - page_off).min((bytes.len() - done) as u64);
        let (phys, flags) = tables::translate(VirtAddr::new(addr))?;
        if !flags.contains(PageTableFlags::USER_ACCESSIBLE) {
            return None;
        }
        let p = tables::phys_to_virt(phys).as_u64() as *mut u8;
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr().add(done), p, n as usize);
        }
        addr += n;
        done += n as usize;
    }
    Some(done)
}

pub fn user_write_in(
    p4: PhysFrame<Size4KiB>,
    virt: VirtAddr,
    bytes: &[u8],
) -> Option<usize> {
    let mut addr = virt.as_u64();
    let mut done = 0usize;
    while done < bytes.len() {
        let page_off = addr & 0xFFF;
        let n = (4096 - page_off).min((bytes.len() - done) as u64);
        let (phys, flags) = tables::translate_at(p4, VirtAddr::new(addr))?;
        if !flags.contains(PageTableFlags::USER_ACCESSIBLE) {
            return None;
        }
        let p = tables::phys_to_virt(phys).as_u64() as *mut u8;
        unsafe {
            core::ptr::copy_nonoverlapping(bytes.as_ptr().add(done), p, n as usize);
        }
        addr += n;
        done += n as usize;
    }
    Some(done)
}

pub fn tables_dump(virt: VirtAddr) {
    let (p4, _) = Cr3::read();
    tables::walk_dump(p4, virt);
}
