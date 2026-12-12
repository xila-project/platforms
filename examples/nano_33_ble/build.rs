//! Generates the linker memory regions and layout constants from nanoflash.

use std::{
    env, fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

fn main() {
    let crash_record_size = if env::var_os("CARGO_FEATURE_CRASH_REPORT").is_some() {
        256
    } else {
        0
    };
    let layout = if env::var_os("CARGO_FEATURE_NATIVE_DEV").is_some()
        || env::var_os("CARGO_FEATURE_NATIVE_LINKED").is_some()
    {
        "layout-native.toml"
    } else {
        "layout.toml"
    };
    nanoflash::build::Build::layout(layout)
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
