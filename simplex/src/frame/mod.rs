pub mod io;
pub mod lk;
pub mod mem;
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
pub use smp::{cpu_id, pu_id};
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

#[unsafe(no_mangle)]
extern "sysv64" fn ipi_dispatch(saved_rsp: u64) {
    crate::proc::ipi_dispatch(saved_rsp)
}

use crate::log;
use core::sync::atomic::{AtomicU16, Ordering};
use x86_64::instructions::interrupts;
use x86_64::instructions::segmentation::{CS, DS, ES, FS, GS, SS, Segment};
use x86_64::instructions::tables::load_tss;
use x86_64::registers::control::{Cr2, Cr4, Cr4Flags, Efer, EferFlags};
use x86_64::structures::gdt::{Descriptor, SegmentSelector};
use x86_64::structures::DescriptorTablePointer;
use x86_64::structures::idt::{InterruptDescriptorTable, InterruptStackFrame};
use x86_64::structures::tss::TaskStateSegment;
use x86_64::VirtAddr;

#[repr(align(16))]
#[allow(dead_code)]
struct AlignedStack<const N: usize>([u8; N]);

static mut TSS: TaskStateSegment = TaskStateSegment::new();
static mut AP_TSS: TaskStateSegment = TaskStateSegment::new();
static mut DOUBLE_FAULT_STACK: AlignedStack<8192> = AlignedStack([0; 8192]);
static mut BOOT_STACK: AlignedStack<65536> = AlignedStack([0; 65536]);
static mut AP_KSTACK: AlignedStack<65536> = AlignedStack([0; 65536]);
static mut GDT_TABLE: [u64; 16] = [0; 16];
static mut IDT: InterruptDescriptorTable = InterruptDescriptorTable::new();
static USER_CS_SEL: AtomicU16 = AtomicU16::new(0);
static USER_SS_SEL: AtomicU16 = AtomicU16::new(0);
static KCS_SEL: AtomicU16 = AtomicU16::new(0);
static KSS_SEL: AtomicU16 = AtomicU16::new(0);
static TSS_SEL: AtomicU16 = AtomicU16::new(0);
pub static AP_TSS_SEL: AtomicU16 = AtomicU16::new(0);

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
    let tss = if crate::frame::smp::cpu_id() == 0 {
        core::ptr::addr_of_mut!(TSS)
    } else {
        core::ptr::addr_of_mut!(AP_TSS)
    };
    unsafe {
        (*tss).privilege_stack_table[0] = top;
        // keep the syscall-entry area in sync: the fast path takes this cpu's
        // current task kernel stack from gs:0 (same stack int 0x80 gets via rsp0)
        let cpu = crate::frame::smp::cpu_id();
        let area = core::ptr::addr_of_mut!(CPU_AREA[cpu]) as *mut u64;
        area.write_volatile(top.as_u64());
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
    fn ipi_stub();
    fn pf_stub();
    fn gp_stub();
    fn ud_stub();
    fn de_stub();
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
        (*core::ptr::addr_of_mut!(AP_TSS)).privilege_stack_table[0] =
            VirtAddr::from_ptr(&*core::ptr::addr_of!(AP_KSTACK)) + 65536;
        (*core::ptr::addr_of_mut!(AP_TSS)).interrupt_stack_table[0] =
            VirtAddr::from_ptr(&*core::ptr::addr_of!(DOUBLE_FAULT_STACK)) + 8192;
    }
    let (ts_lo, ts_hi) = unsafe {
        match Descriptor::tss_segment(&*core::ptr::addr_of!(TSS)) {
            Descriptor::SystemSegment(l, h) => (l, h),
            _ => (0, 0),
        }
    };
    let (tsa_lo, tsa_hi) = unsafe {
        match Descriptor::tss_segment(&*core::ptr::addr_of!(AP_TSS)) {
            Descriptor::SystemSegment(l, h) => (l, h),
            _ => (0, 0),
        }
    };
    let table: [u64; 9] = [
        0,
        0x00AF9A000000FFFF,
        0x00CF92000000FFFF,
        0x00AFFA000000FFFF,
        0x00CFF2000000FFFF,
        ts_lo,
        ts_hi,
        tsa_lo,
        tsa_hi,
    ];
    unsafe {
        core::ptr::copy_nonoverlapping(
            table.as_ptr(),
            core::ptr::addr_of_mut!(GDT_TABLE).cast::<u64>(),
            table.len(),
        );
    }
    gdt_reload();
    unsafe {
        CS::set_reg(SegmentSelector::new(1, x86_64::PrivilegeLevel::Ring0));
        SS::set_reg(SegmentSelector::new(2, x86_64::PrivilegeLevel::Ring0));
        DS::set_reg(SegmentSelector::new(2, x86_64::PrivilegeLevel::Ring0));
        ES::set_reg(SegmentSelector::new(2, x86_64::PrivilegeLevel::Ring0));
        FS::set_reg(SegmentSelector::new(2, x86_64::PrivilegeLevel::Ring0));
        GS::set_reg(SegmentSelector::new(2, x86_64::PrivilegeLevel::Ring0));
        load_tss(SegmentSelector::new(5, x86_64::PrivilegeLevel::Ring0));
    }
    USER_CS_SEL.store(0x18 | 3, Ordering::Relaxed);
    USER_SS_SEL.store(0x20 | 3, Ordering::Relaxed);
    KCS_SEL.store(0x08, Ordering::Relaxed);
    KSS_SEL.store(0x10, Ordering::Relaxed);
    TSS_SEL.store(0x28, Ordering::Relaxed);
    AP_TSS_SEL.store(0x38, Ordering::Relaxed);
    GDT_BASE.store(core::ptr::addr_of!(GDT_TABLE) as u64, Ordering::Relaxed);
    GDT_LIMIT.store((9 * core::mem::size_of::<u64>() - 1) as u64, Ordering::Relaxed);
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
        idt.divide_error.set_handler_addr(stub_addr(de_stub));
        idt[0x20].set_handler_addr(stub_addr(timer_stub));
        idt[0x21].set_handler_addr(stub_addr(keyboard_stub));
        idt[0x50].set_handler_addr(stub_addr(ap_timer_stub));
        idt[0x51].set_handler_addr(stub_addr(ap_timer_stub));
        idt[0x52].set_handler_addr(stub_addr(ipi_stub));
        idt[0x2e].set_handler_fn(ata_irq_handler);
        idt[0x2f].set_handler_fn(ata2_irq_handler);
        idt[0x80]
            .set_handler_addr(stub_addr(syscall_stub))
            .set_privilege_level(x86_64::PrivilegeLevel::Ring3);
        (&*core::ptr::addr_of!(IDT)).load();
    };
    setup_syscall_msrs(0);
}

pub fn switch_to_ap_stack() -> ! {
    let top = core::ptr::addr_of!(AP_KSTACK) as u64 + 65536;
    unsafe {
        core::arch::asm!(
            "mov rsp, {top}",
            "xor ebp, ebp",
            "call {cont}",
            top = in(reg) top,
            cont = in(reg) crate::frame::smp::ap_worker as usize,
            options(noreturn)
        )
    }
}

pub fn wrmsr(msr: u32, val: u64) {
    unsafe {
        core::arch::asm!(
            "wrmsr",
            in("ecx") msr,
            in("eax") val as u32,
            in("edx") (val >> 32) as u32,
            options(nostack)
        );
    }
}

pub fn rdmsr(msr: u32) -> u64 {
    let lo: u32;
    let hi: u32;
    unsafe {
        core::arch::asm!(
            "rdmsr",
            in("ecx") msr,
            out("eax") lo,
            out("edx") hi,
            options(nostack)
        );
    }
    ((hi as u64) << 32) | lo as u64
}

// per-cpu: syscall/sysret fast path (EFER.SCE + STAR/LSTAR/FMASK).
// STAR kernel side uses kcs 0x08 (ss = 0x10), user side ucs 0x1b (ss = 0x23).
// FMASK clears IF/TF/DF so the entry runs with interrupts off until sti.
// per-cpu syscall entry area: GSBase points here; [0] = kernel stack top,
// [1] = scratch for the entry stub, [2] = this cpu's fxsave/fxrstor area.
// userland never uses gs-relative access, so no swapgs dance is needed.
#[repr(align(16))]
pub struct CpuArea(pub [u64; 3]);

static mut CPU_AREA: [CpuArea; 2] = [CpuArea([0; 3]), CpuArea([0; 3])];

pub fn fpu_scratch_ptr() -> *mut u8 {
    let cpu = smp::cpu_id();
    let base = core::ptr::addr_of!(CPU_AREA) as *const u64;
    unsafe { base.add(cpu * 3 + 2).read_volatile() as *mut u8 }
}

pub fn setup_syscall_msrs(cpu: usize) {
    let star = ((user_cs() as u64) << 48) | (0x08u64 << 32);
    let lstar = crate::frame::stubs::syscall_entry as usize as u64;
    let ktop = match cpu {
        1 => core::ptr::addr_of!(crate::frame::stubs::KSTACK_SYS_AP) as u64 + 65536,
        _ => core::ptr::addr_of!(crate::frame::stubs::KSTACK_SYS) as u64 + 65536,
    };
    let fpu = if cpu == 1 {
        core::ptr::addr_of_mut!(crate::frame::stubs::FPU_SCRATCH_AP) as *mut u8 as u64
    } else {
        core::ptr::addr_of_mut!(crate::frame::stubs::FPU_SCRATCH) as *mut u8 as u64
    };
    let area = unsafe { core::ptr::addr_of_mut!(CPU_AREA[cpu]) } as *mut u64;
    unsafe {
        area.write_volatile(ktop);
        area.add(1).write_volatile(0);
        area.add(2).write_volatile(fpu);
    }
    wrmsr(0xC000_0080, rdmsr(0xC000_0080) | 1); // EFER.SCE
    wrmsr(0xC000_0081, star); // STAR
    wrmsr(0xC000_0082, lstar); // LSTAR
    wrmsr(0xC000_0084, 0x700); // FMASK
    wrmsr(0xC000_0101, area as u64); // GSBase
    crate::log!("syscall msrs: cpu={} star={star:#x} lstar={lstar:#x}", cpu);
}

pub fn gdt_reload() {
    let ptr = DescriptorTablePointer {
        base: VirtAddr::new(core::ptr::addr_of!(GDT_TABLE) as u64),
        limit: (9 * core::mem::size_of::<u64>() - 1) as u16,
    };
    unsafe { x86_64::instructions::tables::lgdt(&ptr) };
}

pub fn ap_restore_tables() {
    unsafe {
        gdt_reload();
        Cr4::write(Cr4::read() | Cr4Flags::OSFXSR | Cr4Flags::OSXMMEXCPT_ENABLE);
        let tss_desc = GDT_BASE.load(Ordering::Relaxed)
            + ((AP_TSS_SEL.load(Ordering::Relaxed) >> 3) as u64) * 8;
        let p = tss_desc as *mut u64;
        let v = p.read_volatile();
        p.write_volatile(v & !(1u64 << 41));
        load_tss(SegmentSelector::new(
            AP_TSS_SEL.load(Ordering::Relaxed) >> 3,
            x86_64::PrivilegeLevel::Ring0,
        ));
    }
    setup_syscall_msrs(1);
    fpu_init();
}

extern "x86-interrupt" fn ata_irq_handler(_frame: InterruptStackFrame) {
    crate::dev::ata::irq_ack(0);
}

extern "x86-interrupt" fn ata2_irq_handler(_frame: InterruptStackFrame) {
    crate::dev::ata::irq_ack(2);
}

extern "x86-interrupt" fn net_irq_handler(_frame: InterruptStackFrame) {
    crate::net::irq_ack();
}

// pci intx handlers are picked at net init from the interrupt line the
// firmware wrote into config space, so the entry goes in at runtime
pub fn net_irq_install(line: u8) {
    let v = 0x20 + line;
    if v > 0x2F {
        return;
    }
    let idt = unsafe { &mut *core::ptr::addr_of_mut!(IDT) };
    idt[v].set_handler_fn(net_irq_handler);
}

extern "x86-interrupt" fn breakpoint_handler(frame: InterruptStackFrame) {
    log!("breakpoint at {:#x}", frame.instruction_pointer.as_u64());
}

pub fn ctx_read_pub(rsp: u64, idx: u64) -> u64 {
    unsafe { ctx_read(rsp, idx) }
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
        let grow_lo = crate::proc::STACK_GROW_MIN;
        if cr2 >= grow_lo - 4096 && cr2 < grow_lo {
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
    for w in 0..16u64 {
        let v = unsafe { ctx_read(saved_rsp, 16 + w) };
        emerg_hex(if w < 10 { b'0' + w as u8 } else { b'A' + (w - 10) as u8 }, v);
    }
    emerg_hex(b'F', rip);
    emerg_hex(b'C', cr2);
    emerg_hex(b'P', p4.start_address().as_u64());
    emerg_hex(b'E', err);
    emerg_ctx();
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

fn uart_raw(b: u8) {
    crate::frame::io::outb(0x3F8, b);
}

pub fn modem_raw(b: u8) {
    crate::dev::serial::write_bytes(&[b]);
}

pub fn modem_hex(v: u64) {
    let mut buf = [0u8; 16];
    for i in 0..16 {
        let nib = ((v >> (60 - i * 4)) & 0xF) as u8;
        buf[i] = if nib < 10 { b'0' + nib } else { b'a' + nib - 10 };
    }
    crate::dev::serial::write_bytes(&buf);
    crate::dev::serial::write_bytes(b" ");
}

pub fn modem_nl() {
    crate::dev::serial::write_bytes(b"\r\n");
}

pub fn emerg_hex(tag: u8, v: u64) {
    uart_raw(b'[');
    uart_raw(tag);
    uart_raw(b' ');
    for i in (0..64).rev().step_by(4) {
        let d = ((v >> i) & 0xF) as u8;
        uart_raw(if d < 10 { b'0' + d } else { b'a' + d - 10 });
    }
    uart_raw(b']');
    uart_raw(b' ');
}

fn emerg_ctx() {
    let c = crate::frame::smp::cpu_id() as u64;
    emerg_hex(b'K', c);
}

#[unsafe(no_mangle)]
pub extern "sysv64" fn gp_dispatch(saved_rsp: u64) {
    unsafe { shift_err_frame(saved_rsp) };
    let cs = unsafe { ctx_read(saved_rsp, 16) } as u16;
    let rip = unsafe { ctx_read(saved_rsp, 15) };
    if cs == user_cs() {
        log!("user general protection fault at {:#x}", rip);
        if fault_hook(3, 0, 0, rip, saved_rsp) {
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

#[unsafe(no_mangle)]
pub extern "sysv64" fn de_dispatch(saved_rsp: u64) {
    let cs = unsafe { ctx_read(saved_rsp, 16) } as u16;
    let rip = unsafe { ctx_read(saved_rsp, 15) };
    if cs == user_cs() {
        log!("user divide error at {:#x}", rip);
        if fault_hook(1, 0, 0, rip, saved_rsp) {
            return;
        }
        halt("fault hook returned");
    }
    log!("kernel divide error at {:#x}", rip);
    halt("kernel divide error");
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
