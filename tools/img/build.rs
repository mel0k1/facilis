use std::env;
use std::path::PathBuf;

fn main() {
    println!(
        "cargo:rerun-if-changed={}",
        env::var_os("IMG_KERNEL").unwrap_or_default().to_string_lossy()
    );
    println!("cargo:rerun-if-env-changed=IMG_KERNEL_MTIME");
    let kernel = PathBuf::from(env::var_os("IMG_KERNEL").expect("IMG_KERNEL not set"));
    let out = PathBuf::from(env::var_os("IMG_OUT").expect("IMG_OUT not set"));
    bootloader::DiskImageBuilder::new(kernel)
        .create_bios_image(&out)
        .expect("failed to create bios image");
}
