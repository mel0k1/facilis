use core::sync::atomic::{AtomicU64, Ordering};
use x86_64::registers::control::Cr3;
use x86_64::structures::paging::page_table::PageTableEntry;
use x86_64::structures::paging::{
    FrameAllocator, Page, PageTable, PageTableFlags, PhysFrame, Size4KiB,
};
use x86_64::{PhysAddr, VirtAddr};

static OFFSET: AtomicU64 = AtomicU64::new(0);

pub fn set_offset(off: u64) {
    OFFSET.store(off, Ordering::Relaxed);
}

pub fn phys_to_virt(phys: PhysAddr) -> VirtAddr {
    VirtAddr::new(OFFSET.load(Ordering::Relaxed) + phys.as_u64())
}

pub fn offset_index() -> usize {
    ((OFFSET.load(Ordering::Relaxed) >> 39) & 0x1FF) as usize
}

pub fn ptable(phys: PhysAddr) -> &'static mut PageTable {
    unsafe { &mut *(phys_to_virt(phys).as_u64() as *mut PageTable) }
}

fn zero_table(frame: PhysFrame<Size4KiB>) {
    unsafe { core::ptr::write_bytes(ptable(frame.start_address()) as *mut PageTable, 0, 1) };
}

fn present(entry: &PageTableEntry) -> bool {
    entry.flags().contains(PageTableFlags::PRESENT)
}

pub fn map_at(
    p4: PhysFrame<Size4KiB>,
    page: Page<Size4KiB>,
    frame: PhysFrame<Size4KiB>,
    user: bool,
    leaf_flags: PageTableFlags,
    alloc: &mut dyn FrameAllocator<Size4KiB>,
) {
    let p4t = ptable(p4.start_address());
    let e4 = &mut p4t[page.p4_index()];
    ensure_table(e4, alloc, user);
    let p3t = ptable(e4.addr());
    let e3 = &mut p3t[page.p3_index()];
    ensure_table(e3, alloc, user);
    let p2t = ptable(e3.addr());
    let e2 = &mut p2t[page.p2_index()];
    ensure_table(e2, alloc, user);
    let p1t = ptable(e2.addr());
    let e1 = &mut p1t[page.p1_index()];
    e1.set_addr(frame.start_address(), leaf_flags);
}

fn ensure_table(
    entry: &mut PageTableEntry,
    alloc: &mut dyn FrameAllocator<Size4KiB>,
    user: bool,
) {
    if !present(entry) {
        let f = alloc.allocate_frame().expect("out of frames");
        zero_table(f);
        let mut flags = PageTableFlags::PRESENT | PageTableFlags::WRITABLE;
        if user {
            flags |= PageTableFlags::USER_ACCESSIBLE;
        } else {
            flags |= PageTableFlags::NO_EXECUTE;
        }
        entry.set_addr(f.start_address(), flags);
    }
}

pub fn translate_at(p4: PhysFrame<Size4KiB>, virt: VirtAddr) -> Option<(PhysAddr, PageTableFlags)> {
    let page = Page::containing_address(virt);
    let p4t = ptable(p4.start_address());
    let e = &p4t[page.p4_index()];
    if !present(e) {
        return None;
    }
    let p3t = ptable(e.addr());
    let e3 = &p3t[page.p3_index()];
    if !present(e3) {
        return None;
    }
    if e3.flags().contains(PageTableFlags::HUGE_PAGE) {
        return Some((e3.addr() + (virt.as_u64() & 0x3F_FFFF_FFFF), e3.flags()));
    }
    let p2t = ptable(e3.addr());
    let e2 = &p2t[page.p2_index()];
    if !present(e2) {
        return None;
    }
    if e2.flags().contains(PageTableFlags::HUGE_PAGE) {
        return Some((e2.addr() + (virt.as_u64() & 0x1F_FFFF), e2.flags()));
    }
    let p1t = ptable(e2.addr());
    let e1 = &p1t[page.p1_index()];
    if !present(e1) {
        return None;
    }
    Some((e1.addr() + (virt.as_u64() & 0xFFF), e1.flags()))
}

pub fn translate(virt: VirtAddr) -> Option<(PhysAddr, PageTableFlags)> {
    let (p4, _) = Cr3::read();
    translate_at(p4, virt)
}

pub fn walk_dump(p4: PhysFrame<Size4KiB>, virt: VirtAddr) {
    let page = Page::containing_address(virt);
    let p4t = ptable(p4.start_address());
    let e = &p4t[page.p4_index()];
    crate::log!(
        "p4[{:?}] {:#x} {:?}",
        page.p4_index(),
        e.addr().as_u64(),
        e.flags()
    );
    if !present(e) {
        return;
    }
    let p3t = ptable(e.addr());
    let e3 = &p3t[page.p3_index()];
    crate::log!(
        "p3[{:?}] {:#x} {:?}",
        page.p3_index(),
        e3.addr().as_u64(),
        e3.flags()
    );
    if !present(e3) || e3.flags().contains(PageTableFlags::HUGE_PAGE) {
        return;
    }
    let p2t = ptable(e3.addr());
    let e2 = &p2t[page.p2_index()];
    crate::log!(
        "p2[{:?}] {:#x} {:?}",
        page.p2_index(),
        e2.addr().as_u64(),
        e2.flags()
    );
    if !present(e2) || e2.flags().contains(PageTableFlags::HUGE_PAGE) {
        return;
    }
    let p1t = ptable(e2.addr());
    let e1 = &p1t[page.p1_index()];
    crate::log!(
        "p1[{:?}] {:#x} {:?}",
        page.p1_index(),
        e1.addr().as_u64(),
        e1.flags()
    );
}
