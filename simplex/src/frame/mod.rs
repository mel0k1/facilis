pub mod ata;
pub mod fbcon;
pub mod fbfont;
pub mod keyboard;
pub mod legacy;
pub mod rtc;
pub mod serial;
pub mod stubs;
pub mod tables;

use crate::log;
use core::sync::atomic::{AtomicU16, Ordering};
use x86_64::instructions::interrupts;
use x86_64::instructions::segmentation::{CS, DS, ES, FS, GS, SS, Segment};
use x86_64::instructions::tables::load_tss;
use x86_64::registers::control::{Cr2, Cr4, Cr4Flags, Efer, EferFlags};
use x86_64::structures::gdt::{Descriptor, GlobalDescriptorTable};
use x86_64::structures::idt::{InterruptDescriptorTable, InterruptStackFrame, PageFaultErrorCode};
use x86_64::structures::tss::TaskStateSegment;
use x86_64::VirtAddr;

#[repr(align(16))]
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

pub fn set_user_fault_hook(f: fn(u64, u64, u64) -> !) {
    USER_FAULT_HOOK.store(f as usize, core::sync::atomic::Ordering::Relaxed);
}

fn user_fault(kind: u64, cr2: u64, rip: u64) -> ! {
    let f = USER_FAULT_HOOK.load(core::sync::atomic::Ordering::Relaxed);
    if f == 0 {
        halt("user fault without hook");
    }
    let g: fn(u64, u64, u64) -> ! = unsafe { core::mem::transmute(f) };
    g(kind, cr2, rip)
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
    let idt = unsafe { &mut *core::ptr::addr_of_mut!(IDT) };
    idt.breakpoint.set_handler_fn(breakpoint_handler);
    idt.page_fault.set_handler_fn(page_fault_handler);
    idt.general_protection_fault.set_handler_fn(gpf_handler);
    unsafe {
        idt.double_fault
            .set_handler_fn(double_fault_handler)
            .set_stack_index(0);
        idt[0x20].set_handler_addr(stub_addr(timer_stub));
        idt[0x21].set_handler_addr(stub_addr(keyboard_stub));
        idt[0x2e].set_handler_fn(ata_irq_handler);
        idt[0x80]
            .set_handler_addr(stub_addr(syscall_stub))
            .set_privilege_level(x86_64::PrivilegeLevel::Ring3);
        (&*core::ptr::addr_of!(IDT)).load();
    };
}

extern "x86-interrupt" fn ata_irq_handler(_frame: InterruptStackFrame) {
    ata::irq_ack();
}

extern "x86-interrupt" fn breakpoint_handler(frame: InterruptStackFrame) {
    log!("breakpoint at {:#x}", frame.instruction_pointer.as_u64());
}

extern "x86-interrupt" fn page_fault_handler(frame: InterruptStackFrame, err: PageFaultErrorCode) {
    let cr2 = Cr2::read().expect("cr2 read");
    if frame.code_segment.0 == user_cs() {
        log!(
            "user page fault at {:#x} cr2 {:#x} {:?}",
            frame.instruction_pointer.as_u64(),
            cr2.as_u64(),
            err
        );
        let guard_lo = crate::proc::USER_STACK_GUARD;
        let guard_hi = crate::proc::USER_STACK_TOP - crate::proc::USER_STACK_PAGES * 4096;
        if cr2.as_u64() >= guard_lo && cr2.as_u64() < guard_hi {
            log!("stack guard hit (stack overflow) cr2 {:#x}", cr2.as_u64());
        }
        user_fault(0, cr2.as_u64(), frame.instruction_pointer.as_u64());
    }
    let (p4, _) = x86_64::registers::control::Cr3::read();
    log!(
        "page fault at {:#x} cr2 {:#x} cr3 {:#x}",
        frame.instruction_pointer.as_u64(),
        cr2.as_u64(),
        p4.start_address().as_u64()
    );
    log!("page fault err {:?}", err);
    tables::walk_dump(p4, cr2);
    halt("page fault");
}

extern "x86-interrupt" fn gpf_handler(frame: InterruptStackFrame, err: u64) {
    if frame.code_segment.0 == user_cs() {
        log!(
            "user general protection fault at {:#x} err {}",
            frame.instruction_pointer.as_u64(),
            err
        );
        user_fault(1, 0, frame.instruction_pointer.as_u64());
    }
    log!(
        "general protection fault at {:#x} err {}",
        frame.instruction_pointer.as_u64(),
        err
    );
    halt("general protection fault");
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
