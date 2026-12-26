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
/// The address of the startup accessor in the internal flash, after the vector table
/// (456 bytes). Stored programs hold this address, so a change needs a new link of
/// all of them (Core decision 0411).
const STARTUP_ACCESSOR: u64 = 0x0800_0200;
const STARTUP_ACCESSOR_SIZE: u64 = 0x20;

fn main() {
    // The main stack takes the bottom of the SRAM. The RAM region of the
    // static data and the heap starts above it.
    nanoflash::build::Build::layout("layout.toml")
        .memory("RAM", SRAM + STACK_SIZE, SRAM_SIZE - STACK_SIZE)
        .generate()
        .unwrap_or_else(|error| panic!("cannot generate the board layout: {error}"));
    let code_store = env::var_os("CARGO_FEATURE_CODE_STORE").is_some();
    if code_store {
        // `link.x` places the code at `_stext`. It keeps a value that is set before it.
        println!(
            "cargo:rustc-link-arg-bins=--defsym=_stext={}",
            STARTUP_ACCESSOR + STARTUP_ACCESSOR_SIZE
        );
    }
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
    if code_store {
        let script = out.join("startup_accessor.x");
        // Only builds with `test-code-store` enable `native_loader`'s `stored_image`
        // feature and emit the function; other `code_store` builds reserve the empty
        // 32-byte window so `_stext` stays fixed.
        let required = if env::var_os("CARGO_FEATURE_TEST_CODE_STORE").is_some() {
            format!(
                "ASSERT(ADDR(xila_startup_accessor) == {STARTUP_ACCESSOR}, \
                   \"The startup accessor moved\");\n\
                 ASSERT(SIZEOF(xila_startup_accessor) > 0, \
                   \"The startup accessor is missing\");\n"
            )
        } else {
            String::new()
        };
        fs::write(
            &script,
            format!(
                "SECTIONS {{\n\
                   xila_startup_accessor {STARTUP_ACCESSOR} : {{\n\
                     KEEP(*(xila_startup_accessor))\n\
                   }} > FLASH\n\
                 }} INSERT AFTER .vector_table;\n\
                 {required}\
                 ASSERT(SIZEOF(xila_startup_accessor) <= {STARTUP_ACCESSOR_SIZE}, \
                   \"The startup accessor is larger than its space\");\n"
            ),
        )
        .expect("cannot write the section of the startup accessor");
        println!("cargo:rustc-link-arg-bins=-T{}", script.display());
    }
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
