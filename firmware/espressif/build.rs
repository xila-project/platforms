use std::{
    env,
    time::{SystemTime, UNIX_EPOCH},
};

fn main() {
    // The chip has no clock that survives a power cycle: the firmware starts
    // from the date it was built. `SOURCE_DATE_EPOCH` keeps builds reproducible.
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let epoch = env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or_else(|| {
            println!("cargo:rerun-if-changed=src");
            // The board crates use this crate's build date.
            println!("cargo:rerun-if-changed=../../examples/boards");
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs())
        });
    println!("cargo:rustc-env=XILA_BUILD_EPOCH={epoch}");

    https_client();
    #[cfg(feature = "firmware-update")]
    check_firmware_update();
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

/// Refuses a root key that is not the text form of a public key, so that no
/// firmware without a usable key confirms itself. The firmware refuses an
/// invalid `XILA_FIRMWARE_SECURITY_VERSION` when it is compiled.
#[cfg(feature = "firmware-update")]
fn check_firmware_update() {
    println!("cargo:rerun-if-env-changed=XILA_FIRMWARE_ROOT_PUBLIC_KEY");
    if let Ok(key) = env::var("XILA_FIRMWARE_ROOT_PUBLIC_KEY") {
        assert!(
            package_manifest::decode_public_key(key.trim()).is_some(),
            "XILA_FIRMWARE_ROOT_PUBLIC_KEY is not the text form of a public key"
        );
    }
}
