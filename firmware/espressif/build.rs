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
}

/// Emit `xila_https_client` when the build has the `transport_layer_security`
/// feature and a trust store publisher key. Without the key, the firmware
/// cannot verify a trust store, so it leaves the HTTPS client out of the image
/// instead of linking code that it can never mount (platforms#186).
fn https_client() {
    const VARIABLE: &str = "XILA_TLS_ANCHOR_PUBLIC_KEY";
    println!("cargo:rustc-check-cfg=cfg(xila_https_client)");
    println!("cargo:rerun-if-env-changed={VARIABLE}");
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
    println!("cargo:rustc-cfg=xila_https_client");
}
