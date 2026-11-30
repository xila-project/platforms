//! Puts `memory.x` on the linker search path and links with cortex-m-rt's
//! script. Done here rather than in `.cargo/config.toml`, which a `RUSTFLAGS`
//! environment variable would override.

use std::{
    env, fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

fn main() {
    println!("cargo:rerun-if-changed=memory.x");
    println!("cargo:rerun-if-changed=memory-native.x");
    // The board has no clock that survives a power cycle: the firmware starts
    // from the date it was built. `SOURCE_DATE_EPOCH` keeps builds reproducible.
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
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("none") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let memory_script = if env::var_os("CARGO_FEATURE_NATIVE_DEV").is_some()
        || env::var_os("CARGO_FEATURE_NATIVE_LINKED").is_some()
    {
        "memory-native.x"
    } else {
        "memory.x"
    };
    fs::copy(memory_script, out.join("memory.x")).unwrap();
    println!("cargo:rustc-link-search={}", out.display());
    // The record is outside the stack and heap so it can survive a reset.
    let crash_record_size = if env::var_os("CARGO_FEATURE_CRASH_REPORT").is_some() {
        256
    } else {
        0
    };
    println!("cargo:rustc-link-arg-bins=--defsym=CRASH_RECORD_SIZE={crash_record_size}");
    println!("cargo:rustc-link-arg-bins=-Tlink.x");
}
