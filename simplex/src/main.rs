#![no_std]
#![no_main]
#![feature(abi_x86_interrupt)]

extern crate alloc;

#[forbid(unsafe_code)]
mod elf;
mod frame;
#[forbid(unsafe_code)]
mod fs;
#[forbid(unsafe_code)]
mod proc;
#[forbid(unsafe_code)]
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
    frame::mem::frames_init(&boot_info.memory_regions);
    log!("frames ready");
    frame::init_protection();
    log!("protection ready");
    match &boot_info.framebuffer {
        Optional::Some(fb) => {
            let buf = fb.buffer();
            let (width, height, bpp) = frame::fbcon::probe_dims(fb);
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
    frame::mem::heap_init();
    frame::mem::frames_bitmap_init();
    frame::flush_global_tlb();
    log!("heap ready");
    frame::legacy::init();
    log!("timers ready");
    frame::smp::init();
    if frame::ata::init(0) {
        log!("ata ready");
        if fs::init() {
            fs::mount_boot();
            fs::mount_pseudo_boot();
        }
    } else {
        log!("ata: no drive, only embedded programs");
    }
    proc::boot();
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    if let Some(loc) = info.location() {
        crate::frame::emerg_hex(b'L', loc.line() as u64);
        crate::frame::emerg_hex(b'M', loc.column() as u64);
        log!("panic at {}:{}:{}", loc.file(), loc.line(), loc.column());
    }
    let msg = info.message();
    log!("panic: {}", msg);
    frame::halt("kernel panic")
}
