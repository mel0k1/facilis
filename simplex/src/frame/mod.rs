pub mod ata;
pub mod fbcon;
pub mod fbfont;
pub mod keyboard;
pub mod legacy;
pub mod lk;
pub mod mem;
pub mod rtc;
pub mod serial;
pub mod smp;
pub mod stubs;
pub mod tables;
pub mod task;

pub static GDT_BASE: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub static GDT_LIMIT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub static IDT_BASE: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
pub static IDT_LIMIT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

pub fn idt_base() -> u64 {
    IDT_BASE.load(core::sync::atomic::Ordering::Relaxed)
}

pub fn idt_limit() -> u64 {
    IDT_LIMIT.load(core::sync::atomic::Ordering::Relaxed)
}
pub use task::{fpu_init, fpu_load, fpu_save, fpu_snapshot};
#[unsafe(no_mangle)]
extern "sysv64" fn syscall_dispatch(
    num: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    a4: u64,
    a5: u64,
    a6: u64,
    saved_rsp: u64,
) -> u64 {
    crate::syscall::syscall_dispatch(num, a1, a2, a3, a4, a5, a6, saved_rsp)
}

#[unsafe(no_mangle)]
extern "sysv64" fn timer_dispatch(saved_rsp: u64) {
    crate::proc::timer_tick(saved_rsp)
}

#[unsafe(no_mangle)]
extern "sysv64" fn keyboard_dispatch(saved_rsp: u64) {
    crate::proc::keyboard_irq(saved_rsp)
}

#[unsafe(no_mangle)]
extern "sysv64" fn ap_timer_dispatch(saved_rsp: u64) {
    crate::frame::smp::ap_tick(saved_rsp)
}

use crate::log;
use core::sync::atomic::{AtomicU16, Ordering};
use x86_64::instructions::interrupts;
use x86_64::instructions::segmentation::{CS, DS, ES, FS, GS, SS, Segment};
use x86_64::instructions::tables::load_tss;
use x86_64::registers::control::{Cr2, Cr4, Cr4Flags, Efer, EferFlags};
use x86_64::structures::gdt::{Descriptor, GlobalDescriptorTable, SegmentSelector};
use x86_64::structures::idt::{InterruptDescriptorTable, InterruptStackFrame};
use x86_64::structures::tss::TaskStateSegment;
use x86_64::VirtAddr;

#[repr(align(16))]
#[allow(dead_code)]
struct AlignedStack<const N: usize>([u8; N]);

static mut TSS: TaskStateSegment = TaskStateSegment::new();
static mut DOUBLE_FAULT_STACK: AlignedStack<8192> = AlignedStack([0; 8192]);
static mut BOOT_STACK: AlignedStack<65536> = AlignedStack([0; 65536]);
static mut GDT: Option<GlobalDescriptorTable> = None;
static mut IDT: InterruptDescriptorTable = InterruptDescriptorTable::new();
static USER_CS_SEL: AtomicU16 = AtomicU16::new(0);
static USER_SS_SEL: AtomicU16 = AtomicU16::new(0);
static KCS_SEL: AtomicU16 = AtomicU16::new(0);
static KSS_SEL: AtomicU16 = AtomicU16::new(0);
static TSS_SEL: AtomicU16 = AtomicU16::new(0);

pub fn user_cs() -> u16 {
    USER_CS_SEL.load(Ordering::Relaxed)
}

pub fn user_ss() -> u16 {
    USER_SS_SEL.load(Ordering::Relaxed)
}

pub fn kernel_cs() -> u16 {
    KCS_SEL.load(Ordering::Relaxed)
}

pub fn kernel_ss() -> u16 {
    KSS_SEL.load(Ordering::Relaxed)
}

pub fn set_kernel_stack(top: VirtAddr) {
    unsafe {
        (*core::ptr::addr_of_mut!(TSS)).privilege_stack_table[0] = top;
    }
}

pub fn halt(reason: &str) -> ! {
    log!("{}", reason);
    interrupts::disable();
    loop {
        x86_64::instructions::hlt();
    }
}

pub fn boot_info_p4_index() -> u64 {
    crate::BOOT_INFO_P4_INDEX.load(core::sync::atomic::Ordering::Relaxed)
}

static USER_FAULT_HOOK: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

pub fn set_user_fault_hook(f: fn(u64, u64, u64, u64, u64) -> bool) {
    USER_FAULT_HOOK.store(f as usize, core::sync::atomic::Ordering::Relaxed);
}

fn fault_hook(kind: u64, err: u64, cr2: u64, rip: u64, saved_rsp: u64) -> bool {
    let f = USER_FAULT_HOOK.load(core::sync::atomic::Ordering::Relaxed);
    if f == 0 {
        halt("user fault without hook");
    }
    let g: fn(u64, u64, u64, u64, u64) -> bool = unsafe { core::mem::transmute(f) };
    g(kind, err, cr2, rip, saved_rsp)
}

pub fn switch_to_boot_stack(continuation: usize, arg: usize) -> ! {
    let top = unsafe { VirtAddr::from_ptr(&*core::ptr::addr_of!(BOOT_STACK)) + 65536 };
    unsafe {
        core::arch::asm!(
            "mov rsp, {top}",
            "xor ebp, ebp",
            "call {cont}",
            top = in(reg) top.as_u64(),
            cont = in(reg) continuation,
            in("rdi") arg,
            options(noreturn)
        )
    }
}

fn stub_addr(f: unsafe extern "C" fn()) -> VirtAddr {
    VirtAddr::new(f as usize as u64)
}

unsafe extern "C" {
    fn syscall_stub();
    fn timer_stub();
    fn keyboard_stub();
    fn pf_stub();
    fn gp_stub();
    fn ud_stub();
    fn ap_timer_stub();
}

pub fn init_protection() {
    unsafe {
        Cr4::write(
            Cr4::read()
                | Cr4Flags::OSFXSR
                | Cr4Flags::OSXMMEXCPT_ENABLE,
        );
        Efer::write(Efer::read() | EferFlags::NO_EXECUTE_ENABLE);
    }
    unsafe {
        (*core::ptr::addr_of_mut!(TSS)).privilege_stack_table[0] =
            VirtAddr::from_ptr(&*core::ptr::addr_of!(BOOT_STACK)) + 65536;
        (*core::ptr::addr_of_mut!(TSS)).interrupt_stack_table[0] =
            VirtAddr::from_ptr(&*core::ptr::addr_of!(DOUBLE_FAULT_STACK)) + 8192;
    }
    unsafe {
        core::ptr::write(
            core::ptr::addr_of_mut!(GDT),
            Some(GlobalDescriptorTable::new()),
        );
    }
    let gdt = unsafe { (&mut *core::ptr::addr_of_mut!(GDT)).as_mut().unwrap() };
    let kc = gdt.append(Descriptor::kernel_code_segment());
    let kd = gdt.append(Descriptor::kernel_data_segment());
    let uc = gdt.append(Descriptor::user_code_segment());
    let ud = gdt.append(Descriptor::user_data_segment());
    let ts = unsafe { gdt.append(Descriptor::tss_segment(&*core::ptr::addr_of!(TSS))) };
    unsafe {
        (&*core::ptr::addr_of!(GDT))
            .as_ref()
            .unwrap()
            .load();
        CS::set_reg(kc);
        SS::set_reg(kd);
        DS::set_reg(kd);
        ES::set_reg(kd);
        FS::set_reg(kd);
        GS::set_reg(kd);
        load_tss(ts);
    }
    USER_CS_SEL.store(uc.0 | 3, Ordering::Relaxed);
    USER_SS_SEL.store(ud.0 | 3, Ordering::Relaxed);
    KCS_SEL.store(kc.0, Ordering::Relaxed);
    KSS_SEL.store(kd.0, Ordering::Relaxed);
    TSS_SEL.store(ts.0, Ordering::Relaxed);
    let entries = unsafe { &*core::ptr::addr_of!(GDT) }.as_ref().unwrap().entries();
    GDT_BASE.store(entries.as_ptr() as u64, Ordering::Relaxed);
    GDT_LIMIT.store((entries.len() * core::mem::size_of::<u64>() - 1) as u64, Ordering::Relaxed);
    IDT_BASE.store(core::ptr::addr_of!(IDT) as u64, Ordering::Relaxed);
    IDT_LIMIT.store(
        core::mem::size_of::<InterruptDescriptorTable>() as u64 - 1,
        Ordering::Relaxed,
    );
    let idt = unsafe { &mut *core::ptr::addr_of_mut!(IDT) };
    idt.breakpoint.set_handler_fn(breakpoint_handler);
    unsafe {
        idt.double_fault
            .set_handler_fn(double_fault_handler)
            .set_stack_index(0);
        idt.page_fault.set_handler_addr(stub_addr(pf_stub));
        idt.general_protection_fault.set_handler_addr(stub_addr(gp_stub));
        idt.invalid_opcode.set_handler_addr(stub_addr(ud_stub));
        idt[0x20].set_handler_addr(stub_addr(timer_stub));
        idt[0x21].set_handler_addr(stub_addr(keyboard_stub));
        idt[0x50].set_handler_addr(stub_addr(ap_timer_stub));
        idt[0x51].set_handler_addr(stub_addr(ap_timer_stub));
        idt[0x2e].set_handler_fn(ata_irq_handler);
        idt[0x2f].set_handler_fn(ata2_irq_handler);
        idt[0x80]
            .set_handler_addr(stub_addr(syscall_stub))
            .set_privilege_level(x86_64::PrivilegeLevel::Ring3);
        (&*core::ptr::addr_of!(IDT)).load();
    };
}

pub fn ap_restore_tables() {
    unsafe {
        (&*core::ptr::addr_of!(GDT))
            .as_ref()
            .unwrap()
            .load();
        Cr4::write(Cr4::read() | Cr4Flags::OSFXSR | Cr4Flags::OSXMMEXCPT_ENABLE);
        let tss_desc = GDT_BASE.load(Ordering::Relaxed)
            + ((TSS_SEL.load(Ordering::Relaxed) >> 3) as u64) * 8;
        let p = tss_desc as *mut u64;
        let v = p.read_volatile();
        p.write_volatile(v & !(1u64 << 41));
        load_tss(SegmentSelector::new(
            TSS_SEL.load(Ordering::Relaxed) >> 3,
            x86_64::PrivilegeLevel::Ring0,
        ));
    }
    fpu_init();
}

extern "x86-interrupt" fn ata_irq_handler(_frame: InterruptStackFrame) {
    ata::irq_ack(0);
}

extern "x86-interrupt" fn ata2_irq_handler(_frame: InterruptStackFrame) {
    ata::irq_ack(2);
}

extern "x86-interrupt" fn breakpoint_handler(frame: InterruptStackFrame) {
    log!("breakpoint at {:#x}", frame.instruction_pointer.as_u64());
}

unsafe fn ctx_read(rsp: u64, idx: u64) -> u64 {
    unsafe { ((rsp + idx * 8) as *const u64).read() }
}

unsafe fn ctx_write(rsp: u64, idx: u64, val: u64) {
    unsafe { ((rsp + idx * 8) as *mut u64).write(val) }
}

pub const CTX_RAX: u64 = 14;
pub const CTX_RDI: u64 = 9;
pub const CTX_RSI: u64 = 10;
pub const CTX_RIP: u64 = 15;
pub const CTX_RSP: u64 = 18;
pub const CTX_LEN: usize = 20;

pub fn ctx_get(rsp: u64, idx: u64) -> u64 {
    unsafe { ctx_read(rsp, idx) }
}

pub fn ctx_set(rsp: u64, idx: u64, val: u64) {
    unsafe { ctx_write(rsp, idx, val) }
}

pub fn ctx_snapshot(rsp: u64) -> [u64; CTX_LEN] {
    let mut snap = [0u64; CTX_LEN];
    for (i, v) in snap.iter_mut().enumerate() {
        *v = unsafe { ctx_read(rsp, i as u64) };
    }
    snap
}

pub fn ctx_load(rsp: u64, vals: &[u64; CTX_LEN]) {
    for (i, v) in vals.iter().enumerate() {
        unsafe { ctx_write(rsp, i as u64, *v) };
    }
}

pub fn flush_global_tlb() {
    let cr4 = Cr4::read();
    unsafe {
        Cr4::write(cr4 - Cr4Flags::PAGE_GLOBAL);
        Cr4::write(cr4);
    }
}

unsafe fn shift_err_frame(rsp: u64) {
    for i in 0..5u64 {
        let v = ctx_read(rsp, 16 + i);
        ctx_write(rsp, 15 + i, v);
    }
}

#[unsafe(no_mangle)]
pub extern "sysv64" fn pf_dispatch(saved_rsp: u64) {
    let err = unsafe { ctx_read(saved_rsp, 15) };
    unsafe { shift_err_frame(saved_rsp) };
    let cs = unsafe { ctx_read(saved_rsp, 16) } as u16;
    let rip = unsafe { ctx_read(saved_rsp, 15) };
    let cr2 = Cr2::read().map(|a| a.as_u64()).unwrap_or(0);
    if cs == user_cs() {
        let guard_lo = crate::proc::USER_STACK_GUARD;
        let guard_hi = crate::proc::USER_STACK_TOP - crate::proc::USER_STACK_PAGES * 4096;
        if cr2 >= guard_lo && cr2 < guard_hi {
            log!("stack guard hit (stack overflow) cr2 {:#x}", cr2);
        }
        if fault_hook(0, err, cr2, rip, saved_rsp) {
            return;
        }
        log!(
            "user page fault at {:#x} cr2 {:#x} err {}",
            rip,
            cr2,
            err
        );
        halt("fault hook returned");
    }
    let (p4, _) = x86_64::registers::control::Cr3::read();
    log!(
        "page fault at {:#x} cr2 {:#x} cr3 {:#x}",
        rip,
        cr2,
        p4.start_address().as_u64()
    );
    log!("page fault err {}", err);
    tables::walk_dump(p4, VirtAddr::new(cr2));
    halt("page fault");
}

#[unsafe(no_mangle)]
pub extern "sysv64" fn gp_dispatch(saved_rsp: u64) {
    unsafe { shift_err_frame(saved_rsp) };
    let cs = unsafe { ctx_read(saved_rsp, 16) } as u16;
    let rip = unsafe { ctx_read(saved_rsp, 15) };
    if cs == user_cs() {
        log!("user general protection fault at {:#x}", rip);
        if fault_hook(1, 0, 0, rip, saved_rsp) {
            return;
        }
        halt("fault hook returned");
    }
    log!(
        "general protection fault at {:#x} err {:#x}",
        rip,
        unsafe { ctx_read(saved_rsp, 14) }
    );
    halt("general protection fault");
}

#[unsafe(no_mangle)]
pub extern "sysv64" fn ud_dispatch(saved_rsp: u64) {
    let cs = unsafe { ctx_read(saved_rsp, 16) } as u16;
    let rip = unsafe { ctx_read(saved_rsp, 15) };
    if cs == user_cs() {
        log!("user undefined instruction at {:#x}", rip);
        if fault_hook(2, 0, 0, rip, saved_rsp) {
            return;
        }
        halt("fault hook returned");
    }
    log!("undefined instruction at {:#x}", rip);
    halt("undefined instruction");
}

extern "x86-interrupt" fn double_fault_handler(frame: InterruptStackFrame, _err: u64) -> ! {
    log!(
        "double fault at {:#x} rsp {:#x} cs {:#x}",
        frame.instruction_pointer.as_u64(),
        frame.stack_pointer.as_u64(),
        frame.code_segment.0
    );
    halt("double fault");
}
