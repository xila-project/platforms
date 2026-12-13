//! Generates the linker memory regions from the flash layout.

use std::{
    env, fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

/// Start of the internal SRAM. DTCM, SRAM1 and SRAM2 are contiguous.
const SRAM: u64 = 0x2000_0000;
const SRAM_SIZE: u64 = 320 * 1024;
const STACK_SIZE: u64 = 32 * 1024;

fn main() {
    // The main stack takes the bottom of the SRAM. The RAM region of the
    // static data and the heap starts above it.
    nanoflash::build::Build::layout("layout.toml")
        .memory("RAM", SRAM + STACK_SIZE, SRAM_SIZE - STACK_SIZE)
        .generate()
        .unwrap_or_else(|error| panic!("cannot generate the board layout: {error}"));
    println!("cargo:rustc-link-arg-bins=-Tlink.x");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("missing OUT_DIR"));
    // The main stack grows down to the start of the SRAM. An overflow leaves
    // the SRAM and hits the 32 KiB guard region of the memory protection unit,
    // for any stack frame smaller than the guard (platforms#474). The heap
    // takes the RAM above the static data.
    fs::write(
        out.join("heap.x"),
        format!(
            "_stack_start = ORIGIN(RAM);\n\
             _stack_end = ORIGIN(RAM) - {STACK_SIZE};\n\
             _heap_end = ORIGIN(RAM) + LENGTH(RAM);\n"
        ),
    )
    .expect("cannot write the linker additions");
    println!(
        "cargo:rustc-link-arg-bins=-T{}",
        out.join("heap.x").display()
    );
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let epoch = env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or_else(|| {
            println!("cargo:rerun-if-changed=src");
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs())
        });
    println!("cargo:rustc-env=XILA_BUILD_EPOCH={epoch}");
}
