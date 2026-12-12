use std::{
    env,
    time::{SystemTime, UNIX_EPOCH},
};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        // The crash report backend reads the GNU build identifier of the host
        // executable, so the linker writes one.
        println!("cargo:rustc-link-arg-bin=native_example=-Wl,--build-id=sha1");
    }
    if env::var_os("CARGO_FEATURE_TRANSPORT_LAYER_SECURITY").is_none() {
        return;
    }

    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let epoch = match env::var("SOURCE_DATE_EPOCH") {
        Ok(value) => value
            .parse::<u64>()
            .expect("SOURCE_DATE_EPOCH must be Unix seconds"),
        Err(env::VarError::NotPresent) => {
            println!("cargo:rerun-if-changed=src");
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("the build clock must be at or after the Unix epoch")
                .as_secs()
        }
        Err(error) => panic!("Cannot read SOURCE_DATE_EPOCH: {error}"),
    };
    println!("cargo:rustc-env=XILA_BUILD_EPOCH={epoch}");
}
