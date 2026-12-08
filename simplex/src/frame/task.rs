use alloc::alloc::{alloc, Layout};
use alloc::boxed::Box;

use super::stubs;
use super::{ctx_load, kernel_cs, kernel_ss};

pub const IMAGE_SIZE: u64 = 20 * 8;
/// Frames pushed by interrupts/syscalls from ring3 land at
/// [kstack_top-160, kstack_top). A freshly built task ctx also sat
/// exactly there, so a tick landing between the pick and the first
/// iretq overwrote the handoff context with its own kernel frame and
/// the scheduler resumed the kernel instead of starting the task.
/// Keep the ctx below that landing zone.
pub const INT_GUARD: u64 = 1024;
const IDLE_STACK_SIZE: usize = 65536;
pub const FPU_AREA: usize = 512;

#[repr(align(16))]
struct IdleStack([u8; IDLE_STACK_SIZE]);

static mut IDLE_STACK: [IdleStack; 2] = [IdleStack([0; IDLE_STACK_SIZE]), IdleStack([0; IDLE_STACK_SIZE])];

pub fn idle_rsp(cpu: usize) -> u64 {
    let top = unsafe { core::ptr::addr_of_mut!(IDLE_STACK[cpu]) } as *mut u8 as u64 + IDLE_STACK_SIZE as u64;
    let mut vals = [0u64; 20];
    vals[15] = stubs::idle_loop as usize as u64;
    vals[16] = kernel_cs() as u64;
    vals[17] = 0x202;
    vals[18] = top - 16;
    vals[19] = kernel_ss() as u64;
    let base = top - IMAGE_SIZE - INT_GUARD;
    ctx_load(base, &vals);
    base
}

pub fn activate(rsp: u64) -> ! {
    let rip = unsafe { super::ctx_read(rsp, 15) };
    let cs = unsafe { super::ctx_read(rsp, 16) } as u16;
    if rip == 0 || cs == 0 || cs > 0x2f {
        crate::log!("act BAD rsp={:#x} rip={:#x} cs={:#x}", rsp, rip, cs);
    }
    crate::log!("act go rsp={:#x} rip={:#x}", rsp, rip);
    unsafe { stubs::restore_task(rsp) };
    loop {
        core::hint::spin_loop();
    }
}

pub fn aligned_box(len: usize, align: usize) -> Box<[u8]> {
    let layout = Layout::from_size_align(len, align).expect("bad kernel alloc layout");
    let ptr = unsafe { alloc(layout) };
    if ptr.is_null() {
        super::halt("out of kernel memory");
    }
    unsafe {
        core::ptr::write_bytes(ptr, 0, len);
        Box::from_raw(core::slice::from_raw_parts_mut(ptr, len) as *mut [u8])
    }
}

pub fn fpu_init() {
    unsafe { stubs::init_fp() };
}

pub fn fpu_snapshot() -> [u8; FPU_AREA] {
    let mut area = [0u8; FPU_AREA];
    unsafe { core::ptr::copy_nonoverlapping(stubs::scratch_ptr(), area.as_mut_ptr(), FPU_AREA) };
    area
}

pub fn fpu_save(area: *mut u8) {
    unsafe { core::ptr::copy_nonoverlapping(stubs::scratch_ptr(), area, FPU_AREA) };
}

pub fn fpu_load(area: *const u8) {
    unsafe { core::ptr::copy_nonoverlapping(area, stubs::scratch_ptr(), FPU_AREA) };
}
