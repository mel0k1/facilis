#![no_std]
#![no_main]
#![feature(abi_x86_interrupt)]

extern crate alloc;

mod elf;
mod frame;
mod mem;
mod proc;
mod syscall;

use bootloader_api::info::Optional;
use bootloader_api::BootInfo;
use x86_64::instructions::interrupts;

bootloader_api::entry_point!(kernel_start);

fn kernel_start(boot_info: &'static mut BootInfo) -> ! {
    interrupts::disable();
    frame::serial::init();
    log!("simplex framekernel boot");
    let offset = match boot_info.physical_memory_offset {
        Optional::Some(v) => v,
        Optional::None => frame::halt("bootloader did not map physical memory"),
    };
    frame::tables::set_offset(offset);
    mem::frames_init(&boot_info.memory_regions);
    mem::heap_init();
    frame::legacy::init();
    frame::init_protection();
    proc::boot();
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    frame::halt("kernel panic")
}
