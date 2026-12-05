#![no_std]
#![no_main]
#![feature(abi_x86_interrupt)]

extern crate alloc;

mod elf;
mod frame;
mod fs;
mod lk;
mod mem;
mod proc;
mod syscall;

use bootloader_api::config::{BootloaderConfig, Mapping};
use bootloader_api::info::Optional;
use bootloader_api::BootInfo;
use core::sync::atomic::{AtomicU64, Ordering};
use x86_64::instructions::interrupts;

static BOOTLOADER_CONFIG: BootloaderConfig = {
    let mut config = BootloaderConfig::new_default();
    config.mappings.physical_memory = Some(Mapping::FixedAddress(0x3000_0000_0000));
    config
};

static BOOT_INFO_P4_INDEX: AtomicU64 = AtomicU64::new(u64::MAX);
static FB_P4_INDEX: AtomicU64 = AtomicU64::new(u64::MAX);

bootloader_api::entry_point!(kernel_start, config = &BOOTLOADER_CONFIG);

fn kernel_start(boot_info: &'static mut BootInfo) -> ! {
    interrupts::disable();
    frame::serial::init();
    log!("simplex framekernel boot");
    let bi = boot_info as *const BootInfo as u64;
    BOOT_INFO_P4_INDEX.store((bi >> 39) & 0x1FF, Ordering::Relaxed);
    frame::switch_to_boot_stack(kernel_run as usize, boot_info as *mut BootInfo as usize)
}

extern "C" fn kernel_run(boot_info: &'static mut BootInfo) -> ! {
    let offset = match boot_info.physical_memory_offset {
        Optional::Some(v) => v,
        Optional::None => frame::halt("bootloader did not map physical memory"),
    };
    frame::tables::set_offset(offset);
    mem::frames_init(&boot_info.memory_regions);
    log!("frames ready");
    mem::frames_init(&boot_info.memory_regions);
    log!("frames ready");
    frame::init_protection();
    log!("protection ready");
    match &boot_info.framebuffer {
        Optional::Some(fb) => {
            let buf = fb.buffer();
            let fbp = fb as *const _ as *const u64;
            let fields = unsafe { core::slice::from_raw_parts(fbp.add(1), 6) };
            let width = fields[1] as usize;
            let height = fields[2] as usize;
            let bpp = fields[4] as usize;
            let vaddr = x86_64::VirtAddr::new(buf.as_ptr() as u64);
            FB_P4_INDEX.store((vaddr.as_u64() >> 39) & 0x1FF, Ordering::Relaxed);
            if crate::frame::tables::make_writable(vaddr, buf.len()) {
                frame::fbcon::set_info(
                    vaddr.as_u64() as usize,
                    buf.len(),
                    width,
                    height,
                    width * bpp,
                );
            }
        }
        Optional::None => {}
    }
    mem::heap_init();
    log!("heap ready");
    frame::legacy::init();
    log!("timers ready");
    if frame::ata::init() {
        log!("ata ready");
        fs::init();
    } else {
        log!("ata: no drive, only embedded programs");
    }
    mem::frames_bitmap_init();
    let cr4 = x86_64::registers::control::Cr4::read();
    unsafe {
        x86_64::registers::control::Cr4::write(
            cr4 - x86_64::registers::control::Cr4Flags::PAGE_GLOBAL,
        );
        x86_64::registers::control::Cr4::write(cr4);
    }
    proc::boot();
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    if let Some(loc) = info.location() {
        log!("panic at {}:{}:{}", loc.file(), loc.line(), loc.column());
    }
    let msg = info.message();
    log!("panic: {}", msg);
    frame::halt("kernel panic")
}
