use core::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering};
use x86_64::structures::paging::{Page, PageTableFlags, PhysFrame, Size4KiB};
use x86_64::{PhysAddr, VirtAddr};
use x86_64::registers::control::Cr3;

use crate::frame::tables;
use alloc::vec::Vec;

static ONLINE: AtomicU32 = AtomicU32::new(0);
static AP_TICKS: AtomicU32 = AtomicU32::new(0);
static BSP_ID: AtomicU8 = AtomicU8::new(0);
static AP_SLOT: core::sync::atomic::AtomicU64 =
    core::sync::atomic::AtomicU64::new(u64::MAX);

// per-cpu current cr3 (physical p4 address), written by mem::switch_cr3.
// 0 means "this cpu never loaded a user space" (offline or pre-init).
pub static CURRENT_CR3: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
// tlb shootdown mailbox: the sender posts (cr3, gen) then sends vector 0x52;
// the handler reloads cr3 if this cpu still runs that space and acks the gen.
pub static IPI_REQ_CR3: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
pub static IPI_REQ_GEN: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
pub static IPI_ACK: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
pub static IPI_GEN: AtomicU64 = AtomicU64::new(0);
static IPI_LOCK: AtomicU64 = AtomicU64::new(0);
static AP_APIC_ID: AtomicU8 = AtomicU8::new(0);

pub const IPI_VECTOR: u32 = 0x52;

pub fn note_cr3(f: PhysFrame<Size4KiB>) {
    CURRENT_CR3[cpu_id()].store(f.start_address().as_u64(), Ordering::Release);
}

pub fn lapic_eoi() {
    write32(lapic_base() + 0xB0, 0);
}

fn apic_id_of(cpu: usize) -> u8 {
    if cpu == 1 {
        AP_APIC_ID.load(Ordering::Relaxed)
    } else {
        BSP_ID.load(Ordering::Relaxed)
    }
}

// send a TLB shootdown IPI to `cpu` if it still runs `cr3`, bounded ack wait.
// correctness does not depend on the ack: a pended IPI (IF=0 inside a syscall)
// delivers at the next iretq, before any userland runs on that cpu; and every
// cr3 load is itself a full non-global flush, so a task resumed from blocked
// state always starts with a fresh TLB. the ack only shrinks the stale window.
pub fn shootdown(p4: PhysFrame<Size4KiB>) {
    let me = cpu_id();
    let cr3v = p4.start_address().as_u64();
    let mut n = 0usize;
    let mut targets = [0usize; 2];
    for cpu in 0..2usize {
        if cpu == me {
            continue;
        }
        if CURRENT_CR3[cpu].load(Ordering::Acquire) == cr3v {
            targets[n] = cpu;
            n += 1;
        }
    }
    if n == 0 {
        return;
    }
    let gen = IPI_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    while IPI_LOCK.swap(1, Ordering::Acquire) != 0 {
        core::hint::spin_loop();
    }
    for i in 0..n {
        let cpu = targets[i];
        IPI_REQ_CR3[cpu].store(cr3v, Ordering::Relaxed);
        IPI_REQ_GEN[cpu].store(gen, Ordering::Relaxed);
    }
    core::sync::atomic::fence(Ordering::SeqCst);
    let base = lapic_base();
    for i in 0..n {
        let dest = (apic_id_of(targets[i]) as u32) << 24;
        write32(base + 0x310, dest);
        write32(base + 0x300, IPI_VECTOR << 8);
    }
    let mut budget = 2_000_000usize;
    loop {
        let mut done = true;
        for i in 0..n {
            if IPI_ACK[targets[i]].load(Ordering::Acquire) != gen {
                done = false;
            }
        }
        if done || budget == 0 {
            break;
        }
        budget -= 1;
        core::hint::spin_loop();
    }
    IPI_LOCK.store(0, Ordering::Release);
}

core::arch::global_asm!(
    ".intel_syntax noprefix",
    ".section .text.smp_tramp",
    ".global smp_tramp_start",
    "smp_tramp_start:",
    ".code16",
    "xor eax, eax",
    "mov ds, ax",
    "mov es, ax",
    "mov ss, ax",
    "mov sp, 0x7c00",
    "cli",
    "lgdt [0x8420]",
    "mov word ptr [0x9000], 1",
    "mov eax, cr0",
    "or eax, 1",
    "mov cr0, eax",
    "mov word ptr [0x9000], 2",
    "tramp_far1:",
    ".byte 0x66, 0xEA",
    ".long tramp_pm32",
    ".word 24",
    "tramp_pm32:",
    ".code32",
    "mov word ptr [0x9000], 3",
    "mov ax, 16",
    "mov ds, ax",
    "mov es, ax",
    "mov ss, ax",
    "mov fs, ax",
    "mov gs, ax",
    "mov eax, cr4",
    "or eax, 0x20",
    "mov cr4, eax",
    "mov eax, [0x8428]",
    "mov cr3, eax",
    "mov word ptr [0x9000], 4",
    "mov ecx, 0xC0000080",
    "rdmsr",
    "or eax, 0x100",
    "or eax, 0x800",
    "wrmsr",
    "mov word ptr [0x9000], 5",
    "mov eax, cr0",
    "or eax, 0x80000000",
    "and eax, 0x9FFFFFFF",
    "mov cr0, eax",
    "mov word ptr [0x9000], 6",
    "tramp_far2:",
    ".byte 0xEA",
    ".long tramp_lm64",
    ".word 8",
    "tramp_lm64:",
    ".code64",
    "mov word ptr [0x9000], 7",
    "mov ax, 16",
    "mov ds, ax",
    "mov es, ax",
    "mov ss, ax",
    "mov ax, 0",
    "mov fs, ax",
    "mov gs, ax",
    "lidt [rip + tramp_idt_desc]",
    "mov word ptr [0x9000], 8",
    "mov rsp, [rip + tramp_rsp_slot]",
    "mov rdi, [rip + tramp_ap_slot]",
    "mov rax, [rip + tramp_entry_slot]",
    "mov word ptr [0x9000], 9",
    "call rax",
    "tramp_halt:",
    "cli",
    "hlt",
    "jmp tramp_halt",
    ".balign 8",
    "tramp_rsp_slot:",
    ".quad 0",
    "tramp_entry_slot:",
    ".quad 0",
    "tramp_ap_slot:",
    ".quad 0",
    ".balign 8",
    "tramp_idt_desc:",
    ".word 0",
    ".quad 0",
    ".global smp_tramp_end",
    "smp_tramp_end:",
);

extern "C" {
    static smp_tramp_start: u8;
    static smp_tramp_end: u8;
    static tramp_rsp_slot: u64;
    static tramp_entry_slot: u64;
    static tramp_ap_slot: u64;
    static tramp_idt_desc: u8;
    static tramp_pm32: u8;
    static tramp_lm64: u8;
    static tramp_far1: u8;
    static tramp_far2: u8;
}

extern "sysv64" fn ap_main(idx: u64) -> ! {
    AP_SLOT.store(idx, core::sync::atomic::Ordering::Relaxed);
    unsafe {
        core::ptr::write_volatile(core::ptr::addr_of!(ONLINE) as *mut u32, 1);
    }
    crate::frame::ap_restore_tables();
    crate::frame::switch_to_ap_stack();
}

pub extern "sysv64" fn ap_worker() -> ! {
    let base = lapic_base();
    write32(base + 0xF0, 0x151);
    write32(base + 0x3E0, 0x3);
    write32(base + 0x320, 0x20050);
    write32(base + 0x380, 625_000);
    let (f, _) = Cr3::read();
    CURRENT_CR3[1].store(f.start_address().as_u64(), Ordering::Release);
    loop {
        x86_64::instructions::interrupts::enable();
        x86_64::instructions::hlt();
        if AP_TICKS.load(Ordering::Relaxed) & 0xF == 0 {
            core::hint::spin_loop();
        }
    }
}

pub fn ap_tick(_saved_rsp: u64) {
    write32(lapic_base() + 0xB0, 0);
    AP_TICKS.fetch_add(1, Ordering::Relaxed);
    if (_saved_rsp >> 48) != 0xffff {
        crate::proc::wake_sleepers(crate::dev::legacy::uptime_ms());
        return;
    }
    crate::proc::wake_sleepers(crate::dev::legacy::uptime_ms());
    crate::proc::record_saved(_saved_rsp);
    if crate::proc::can_preempt() {
        crate::proc::schedule_switch();
    }
}

fn read8(phys: u64) -> u8 {
    unsafe {
        (tables::phys_to_virt(PhysAddr::new(phys)).as_u64() as *const u8).read_volatile()
    }
}

fn read16(phys: u64) -> u16 {
    let mut v = 0u16;
    for i in 0..2 {
        v |= (read8(phys + i) as u16) << (i * 8);
    }
    v
}

fn read32(phys: u64) -> u32 {
    let mut v = 0u32;
    for i in 0..4 {
        v |= (read8(phys + i) as u32) << (i * 8);
    }
    v
}

fn read64(phys: u64) -> u64 {
    let mut v = 0u64;
    for i in 0..8 {
        v |= (read8(phys + i) as u64) << (i * 8);
    }
    v
}

fn write32(phys: u64, val: u32) {
    unsafe {
        (tables::phys_to_virt(PhysAddr::new(phys)).as_u64() as *mut u32).write_volatile(val);
    }
}

fn write64(phys: u64, val: u64) {
    unsafe {
        (tables::phys_to_virt(PhysAddr::new(phys)).as_u64() as *mut u64).write_volatile(val);
    }
}

fn check_rsdp(a: u64) -> Option<u64> {
    const SIG: [u8; 8] = *b"RSD PTR ";
    for (i, b) in SIG.iter().enumerate() {
        if read8(a + i as u64) != *b {
            return None;
        }
    }
    let mut sum = 0u8;
    for i in 0..20 {
        sum = sum.wrapping_add(read8(a + i));
    }
    if sum == 0 {
        Some(a)
    } else {
        None
    }
}

fn find_rsdp() -> Option<u64> {
    let seg = read16(0x40E) as u64;
    if seg != 0 {
        let ebda = seg << 4;
        let mut a = ebda;
        while a + 20 < ebda + 1024 {
            if let Some(p) = check_rsdp(a) {
                return Some(p);
            }
            a += 16;
        }
    }
    let mut a = 0xE0000;
    while a + 20 < 0x100000 {
        if let Some(p) = check_rsdp(a) {
            return Some(p);
        }
        a += 16;
    }
    None
}

fn sig_at(phys: u64, sig: &[u8; 4]) -> bool {
    for (i, b) in sig.iter().enumerate() {
        if read8(phys + i as u64) != *b {
            return false;
        }
    }
    true
}

fn find_madt() -> Option<u64> {
    let rsdp = find_rsdp()?;
    let rev = read8(rsdp + 15);
    if rev >= 2 {
        let xsdt = read64(rsdp + 24);
        if xsdt == 0 {
            return None;
        }
        let len = read32(xsdt + 4) as u64;
        if len < 36 {
            return None;
        }
        let n = (len - 36) / 8;
        for i in 0..n {
            let t = read64(xsdt + 36 + i * 8);
            if sig_at(t, b"APIC") {
                return Some(t);
            }
        }
    } else {
        let rsdt = read32(rsdp + 16) as u64;
        if rsdt == 0 {
            return None;
        }
        let len = read32(rsdt + 4) as u64;
        if len < 36 {
            return None;
        }
        let n = (len - 36) / 4;
        for i in 0..n {
            let t = read32(rsdt + 36 + i * 4) as u64;
            if sig_at(t, b"APIC") {
                return Some(t);
            }
        }
    }
    None
}

fn madt_targets() -> Vec<u8> {
    let mut out = Vec::new();
    let madt = match find_madt() {
        Some(t) => t,
        None => return out,
    };
    let len = read32(madt + 4) as u64;
    let mut off = 44u64;
    while off + 2 <= len {
        let ty = read8(madt + off);
        let el = read8(madt + off + 1) as u64;
        if el < 2 {
            break;
        }
        if ty == 0 && el >= 8 && off + 8 <= len {
            let apic_id = read8(madt + off + 3);
            let flags = read32(madt + off + 4);
            if flags & 1 != 0 {
                out.push(apic_id);
            }
        }
        off += el;
    }
    out
}

fn rdmsr_raw(msr: u32) -> u64 {
    let hi: u32;
    let lo: u32;
    unsafe {
        core::arch::asm!(
            "rdmsr",
            in("ecx") msr,
            out("eax") lo,
            out("edx") hi,
        );
    }
    ((hi as u64) << 32) | lo as u64
}

pub fn lapic_id_raw() -> u8 {
    (read32(lapic_base() + 0x20) >> 24) as u8
}

pub fn cpu_id() -> usize {
    let tr: u16;
    unsafe { core::arch::asm!("str {0}", out(reg) tr, options(nomem, nostack)) };
    if tr == crate::frame::AP_TSS_SEL.load(Ordering::Relaxed) {
        1
    } else {
        0
    }
}

pub fn pu_id() -> usize {
    let tr: u16;
    unsafe { core::arch::asm!("str {0}", out(reg) tr, options(nomem, nostack)) };
    if tr == crate::frame::AP_TSS_SEL.load(Ordering::Relaxed) {
        AP_SLOT.load(Ordering::Relaxed) as usize
    } else {
        0
    }
}

fn lapic_base() -> u64 {
    rdmsr_raw(0x1B) & 0xFFFFF000
}

fn spin_ms(ms: u64) {
    let dl = crate::dev::legacy::uptime_ms() + ms;
    while crate::dev::legacy::uptime_ms() < dl {
        core::hint::spin_loop();
    }
}

pub fn init() {
    crate::frame::mem::reserve_frames(0x8000, 2);
    let targets = madt_targets();
    if targets.is_empty() {
        crate::log!("smp: aps=1 online=1");
        return;
    }
    crate::log!("smp: madt targets {:?}", targets);
    let base = lapic_base();
    let bsp_id = (read32(base + 0x20) >> 24) & 0xFF;
    BSP_ID.store(bsp_id as u8, Ordering::Relaxed);
    let mut targets: Vec<u8> = targets.into_iter().filter(|t| *t != bsp_id as u8).collect();
    if targets.len() > 1 {
        targets.truncate(1);
    }
    if let Some(&ap) = targets.first() {
        AP_APIC_ID.store(ap, Ordering::Relaxed);
    }
    let total = targets.len() + 1;
    if targets.is_empty() {
        crate::log!("smp: aps={} online=1", total);
        return;
    }
    let (start_v, end_v) = unsafe {
        (
            &smp_tramp_start as *const u8 as u64,
            &smp_tramp_end as *const u8 as u64,
        )
    };
    let size = end_v - start_v;
    let mut i = 0u64;
    while i < size {
        let b = unsafe { ((start_v + i) as *const u8).read_volatile() };
        unsafe {
            (tables::phys_to_virt(PhysAddr::new(0x8000 + i)).as_u64() as *mut u8)
                .write_volatile(b);
        }
        i += 1;
    }
    let off = |sym: u64| -> u64 { sym - start_v };
    let patch32 = |phys: u64, val: u32| unsafe {
        let q = tables::phys_to_virt(PhysAddr::new(phys)).as_u64() as *mut u16;
        q.write_unaligned(val as u16);
        q.add(1).write_unaligned((val >> 16) as u16);
    };
    let far1 = unsafe { &tramp_far1 as *const u8 as u64 };
    let far2 = unsafe { &tramp_far2 as *const u8 as u64 };
    let pm32 = unsafe { &tramp_pm32 as *const u8 as u64 };
    let lm64 = unsafe { &tramp_lm64 as *const u8 as u64 };
    patch32(0x8000 + off(far1) + 2, (0x8000 + off(pm32)) as u32);
    patch32(0x8000 + off(far2) + 1, (0x8000 + off(lm64)) as u32);
    x86_64::instructions::interrupts::enable();
    let (start_v, end_v) = unsafe {
        (
            &smp_tramp_start as *const u8 as u64,
            &smp_tramp_end as *const u8 as u64,
        )
    };
    let size = end_v - start_v;
    let (p4, _) = Cr3::read();
    for i in 0..2 {
        let v = VirtAddr::new(0x8000 + i * 4096);
        let page = Page::containing_address(v);
        let frame = PhysFrame::<Size4KiB>::containing_address(PhysAddr::new(0x8000 + i * 4096));
        let flags = PageTableFlags::PRESENT | PageTableFlags::WRITABLE;
        crate::frame::mem::map_user_page_flags(p4, page, frame, flags);
    }
    let (rsp_slot, entry_slot, idt_desc, ap_slot) = unsafe {
        (
            &tramp_rsp_slot as *const u64 as u64,
            &tramp_entry_slot as *const u64 as u64,
            &tramp_idt_desc as *const u8 as u64,
            &tramp_ap_slot as *const u64 as u64,
        )
    };
    let slot_off = |sym: u64| -> u64 { 0x8000 + (sym - start_v) };
    unsafe {
        write64(slot_off(rsp_slot), 0x9F00);
    }
    write64(slot_off(entry_slot), ap_main as u64);
    write64(slot_off(ap_slot), 0);
    let ib = crate::frame::idt_base();
    for i in 0..4u64 {
        let half = ((ib >> (i * 16)) & 0xFFFF) as u16;
        unsafe {
            (tables::phys_to_virt(PhysAddr::new(slot_off(idt_desc) + 2 + i * 2)).as_u64()
                as *mut u16)
                .write_volatile(half);
        }
    }
    let lim = crate::frame::idt_limit() as u16;
    unsafe {
        (tables::phys_to_virt(PhysAddr::new(slot_off(idt_desc))).as_u64() as *mut u16)
            .write_volatile(lim);
    }
    write64(0x8400, 0);
    write64(0x8408, 0x00AF9A000000FFFF);
    write64(0x8410, 0x00CF93000000FFFF);
    write64(0x8418, 0x00CF9A000000FFFF);
    unsafe {
        (tables::phys_to_virt(PhysAddr::new(0x8420)).as_u64() as *mut u16)
            .write_volatile(0x1F);
        let dp = tables::phys_to_virt(PhysAddr::new(0x8422)).as_u64() as *mut u16;
        dp.write_volatile(0x8400);
        dp.add(1).write_volatile(0);
    }
    write64(0x8428, p4.start_address().as_u64());
    for (i, t) in targets.iter().enumerate() {
        write64(slot_off(ap_slot), *t as u64);
        write32(base + 0x310, (*t as u32) << 24);
        write32(base + 0x300, 0x00004500);
        spin_ms(10);
        write32(base + 0x310, (*t as u32) << 24);
        write32(base + 0x300, 0x00004600 | 0x8);
        spin_ms(2);
        if unsafe { (core::ptr::addr_of!(ONLINE) as *const u32).read_volatile() } as usize <= i {
            write32(base + 0x310, (*t as u32) << 24);
            write32(base + 0x300, 0x00004600 | 0x8);
            spin_ms(10);
        }
    }
    spin_ms(100);
    let online = 1 + unsafe { (core::ptr::addr_of!(ONLINE) as *const u32).read_volatile() } as usize;
    crate::log!("smp: aps={} online={}", total, online);
    if online > 1 {
        spin_ms(40);
        let t = AP_TICKS.load(Ordering::Relaxed);
        if t > 0 {
            crate::log!("smp: ap worker ticks={}", t);
        }
    }
}
