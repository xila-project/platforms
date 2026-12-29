// The build script of each firmware with a build date includes this file. Such a
// board has no clock that survives a power cycle: the firmware starts from the
// date of its build.

/// Writes the date of the build, in seconds since the Unix epoch, to
/// `$OUT_DIR/build_epoch`. The firmware reads it with `include!`.
/// `SOURCE_DATE_EPOCH` keeps builds reproducible. Without it, the date is the
/// time of the build, and a change in a `watched` directory gives a new date.
fn write_build_epoch(watched: &[&str]) {
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let epoch = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or_else(|| {
            for directory in watched {
                println!("cargo:rerun-if-changed={directory}");
            }
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs())
        });
    let out = std::env::var_os("OUT_DIR").expect("missing OUT_DIR");
    let file = std::path::Path::new(&out).join("build_epoch");
    std::fs::write(file, epoch.to_string()).expect("cannot write the build date");
}
