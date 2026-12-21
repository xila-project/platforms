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

/// Emit `xila_https_client` for the smaller heap of the USB human interface
/// variant, under the same condition as the firmware crate. The firmware build
/// script checks the key and the compiler workaround (decision 0079).
fn https_client() {
    const KEY: &str = "XILA_TLS_ANCHOR_PUBLIC_KEY";
    println!("cargo:rustc-check-cfg=cfg(xila_https_client)");
    println!("cargo:rerun-if-env-changed={KEY}");
    if std::env::var_os("CARGO_FEATURE_TRANSPORT_LAYER_SECURITY").is_some()
        && !std::env::var(KEY).unwrap_or_default().is_empty()
    {
        println!("cargo:rustc-cfg=xila_https_client");
    }
}
