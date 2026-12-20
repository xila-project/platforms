include!("../build_support.rs");

fn main() {
    build_board();
    https_client();
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("xtensa") {
        println!("cargo:rerun-if-changed=main_stack.x");
        let directory = std::env::var("CARGO_MANIFEST_DIR").expect("missing manifest directory");
        println!("cargo:rustc-link-arg=-T{directory}/main_stack.x");
    }
}

/// Emit `xila_https_client` under the same condition as the firmware crate,
/// which also checks the format of the key (decision 0079).
///
/// Espressif Rust 1.100 generates wrong literal loads in the Rustls handshake
/// parser unless the final binary is built with `-C llvm-args=-combiner-disabled`
/// (platforms#432). tools/dev/build_espressif_image.sh passes that option and
/// sets `XILA_XTENSA_COMBINER_DISABLED=1`. Refuse a build with the HTTPS
/// client on Xtensa without it, so that a direct Cargo build cannot produce
/// a wrong parser without an error.
fn https_client() {
    const KEY: &str = "XILA_TLS_ANCHOR_PUBLIC_KEY";
    const COMBINER: &str = "XILA_XTENSA_COMBINER_DISABLED";
    println!("cargo:rustc-check-cfg=cfg(xila_https_client)");
    println!("cargo:rerun-if-env-changed={KEY}");
    println!("cargo:rerun-if-env-changed={COMBINER}");
    if std::env::var_os("CARGO_FEATURE_TRANSPORT_LAYER_SECURITY").is_none()
        || std::env::var(KEY).unwrap_or_default().is_empty()
    {
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("xtensa")
        && std::env::var(COMBINER).as_deref() != Ok("1")
    {
        panic!(
            "a build with {KEY} needs the compiler workaround of platforms#432: \
             use tools/dev/build_espressif_image.sh (the board build tasks), or pass \
             `-C llvm-args=-combiner-disabled` to the final binary and set {COMBINER}=1"
        );
    }
    println!("cargo:rustc-cfg=xila_https_client");
}
