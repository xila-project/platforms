//! Generates the linker memory regions from the flash layout.

use std::{
    env, fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

fn main() {
    // DTCM, SRAM1 and SRAM2 are contiguous.
    nanoflash::build::Build::layout("layout.toml")
        .memory("RAM", 0x2000_0000, 320 * 1024)
        .generate()
        .unwrap_or_else(|error| panic!("cannot generate the board layout: {error}"));
    println!("cargo:rustc-link-arg-bins=-Tlink.x");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("missing OUT_DIR"));
    // The main stack takes the top of the RAM, the heap the RAM below it.
    fs::write(
        out.join("heap.x"),
        "_heap_end = ORIGIN(RAM) + LENGTH(RAM) - 32K;\n",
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
