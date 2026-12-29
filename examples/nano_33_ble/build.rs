//! Generates the linker memory regions and layout constants from nanoflash.

use std::{env, fs, path::PathBuf};

include!("../../firmware/build_date.rs");

fn main() {
    let crash_record_size = if env::var_os("CARGO_FEATURE_CRASH_REPORT").is_some() {
        256
    } else {
        0
    };
    nanoflash::build::Build::layout("layout.toml")
        .memory("RAM", 0x2000_0000, 256 * 1024 - crash_record_size)
        .generate()
        .unwrap_or_else(|error| panic!("cannot generate the board layout: {error}"));
    println!("cargo:rustc-link-arg-bins=-Tlink.x");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("missing OUT_DIR"));
    fs::write(
        out.join("nano_extra.x"),
        r#"_heap_end = ORIGIN(RAM) + LENGTH(RAM) - 32K;
MEMORY
{
  CRASH_RECORD (rwx) : ORIGIN = ORIGIN(RAM) + LENGTH(RAM), LENGTH = CRASH_RECORD_SIZE
}
SECTIONS
{
  .crash_record (NOLOAD) :
  {
    KEEP(*(.crash_record));
  } > CRASH_RECORD
}
"#,
    )
    .expect("cannot write the Nano linker additions");
    println!(
        "cargo:rustc-link-arg-bins=-T{}",
        out.join("nano_extra.x").display()
    );
    println!("cargo:rustc-link-arg-bins=--defsym=CRASH_RECORD_SIZE={crash_record_size}");
    write_build_epoch(&["src"]);
}
