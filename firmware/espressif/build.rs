use std::env;

include!("../build_date.rs");

fn main() {
    // The board crates use this crate's build date.
    write_build_epoch(&["src", "../../examples/boards"]);

    https_client();
    stackful_with_wifi();
}

/// A native program and a Python script run on their own stack in the main task. The scheduler of
/// the radio, `esp-rtos`, checks at each task switch that the stack pointer is in the stack of the
/// task, and stops the board (platforms#946). tools/dev/build_espressif_image.sh switches this check
/// off for an image with such programs. Refuse a build without the option, which would stop at the
/// first program.
fn stackful_with_wifi() {
    const CHECK: &str = "ESP_RTOS_CONFIG_STACK_POINTER_RANGE_CHECK";
    println!("cargo:rerun-if-env-changed={CHECK}");
    if env::var_os("CARGO_FEATURE_STACKFUL").is_some()
        && env::var_os("CARGO_FEATURE_WIFI").is_some()
        && env::var(CHECK).as_deref() != Ok("false")
    {
        panic!(
            "native programs or Python together with `wifi` need {CHECK}=false: build with \
             tools/dev/build_espressif_image.sh, which sets it (platforms#946)"
        );
    }
}

/// Emit `xila_https_client` when the build has the `transport_layer_security`
/// feature and a trust store publisher key. Without the key, the firmware
/// cannot verify a trust store, so it leaves the HTTPS client out of the image
/// instead of linking code that it can never mount (platforms#186).
///
/// Espressif Rust 1.100 generates wrong literal loads in the Rustls handshake
/// parser unless the final binary is built with `-C llvm-args=-combiner-disabled`
/// (platforms#432). tools/dev/build_espressif_image.sh passes that option and
/// sets `XILA_XTENSA_COMBINER_DISABLED=1`. Refuse an Xtensa build with the
/// client without it, so that a direct Cargo build, with any spelling of the
/// features, cannot produce a wrong parser without an error.
fn https_client() {
    const VARIABLE: &str = "XILA_TLS_ANCHOR_PUBLIC_KEY";
    const COMBINER: &str = "XILA_XTENSA_COMBINER_DISABLED";
    println!("cargo:rustc-check-cfg=cfg(xila_https_client)");
    println!("cargo:rerun-if-env-changed={VARIABLE}");
    println!("cargo:rerun-if-env-changed={COMBINER}");
    if env::var_os("CARGO_FEATURE_TRANSPORT_LAYER_SECURITY").is_none() {
        return;
    }
    let key = env::var(VARIABLE).unwrap_or_default();
    if key.is_empty() {
        println!(
            "cargo:warning=Verified HTTPS is not built: {VARIABLE} sets no trust store publisher key"
        );
        return;
    }
    // A 32-byte Ed25519 public key in hexadecimal. The firmware checks the
    // point itself; this check stops a mistyped key before it reaches a board.
    if key.len() != 64 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        panic!("{VARIABLE} must be 64 hexadecimal digits (an Ed25519 public key)");
    }
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("xtensa")
        && env::var(COMBINER).as_deref() != Ok("1")
    {
        panic!(
            "a build with {VARIABLE} needs the compiler workaround of platforms#432: \
             use tools/dev/build_espressif_image.sh (the board build tasks), or pass \
             `-C llvm-args=-combiner-disabled` to the final binary and set {COMBINER}=1"
        );
    }
    println!("cargo:rustc-cfg=xila_https_client");
}
