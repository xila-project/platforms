#![cfg(any(target_os = "linux", target_os = "macos"))]
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};
// The image is read back with the file system of the firmware.
tools_image::instantiate_global_allocator!();

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "xila-seed-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(path.join("root/applications/executables")).unwrap();
        fs::write(
            path.join("root/applications/executables/example"),
            vec![42; 18000],
        )
        .unwrap();
        Self(path)
    }
    fn build(&self, name: &str) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_fs_image"))
            .arg(self.0.join(name))
            .args(["4194304", "--root"])
            .arg(self.0.join("root"))
            .output()
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn populated_images_are_verified_and_reproducible() {
    let f = Fixture::new();
    for name in ["one.img", "two.img"] {
        let output = f.build(name);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("Verified"));
    }
    assert_eq!(
        fs::read(f.0.join("one.img")).unwrap(),
        fs::read(f.0.join("two.img")).unwrap()
    );
    let before = fs::read(f.0.join("one.img")).unwrap();
    assert!(!f.build("one.img").status.success());
    assert_eq!(before, fs::read(f.0.join("one.img")).unwrap());
}
#[cfg(unix)]
#[test]
fn rejects_symlinks_without_leaving_an_image() {
    let f = Fixture::new();
    std::os::unix::fs::symlink("/etc/passwd", f.0.join("root/link")).unwrap();
    assert!(!f.build("bad.img").status.success());
    assert!(!f.0.join("bad.img").exists());
}
#[test]
fn out_of_space_removes_incomplete_output() {
    let f = Fixture::new();
    fs::write(
        f.0.join("root/applications/executables/huge"),
        vec![1; 5 * 1024 * 1024],
    )
    .unwrap();
    assert!(!f.build("full.img").status.success());
    assert!(!f.0.join("full.img").exists());
}

fn write_bundle(root: &std::path::Path, app: &str) {
    let bundle = root.join(format!("dev.xila.{}", app.replace('_', "-")));
    fs::create_dir_all(bundle.join(".xila")).unwrap();
    fs::create_dir_all(bundle.join("executables")).unwrap();
    fs::write(
        bundle.join(".xila/manifest.json"),
        format!("manifest for {app}"),
    )
    .unwrap();
    fs::write(
        bundle.join(format!("executables/{app}.wasm")),
        format!("guest fixture for {app}"),
    )
    .unwrap();
    fs::create_dir(bundle.join("shortcuts")).unwrap();
    fs::write(
        bundle.join("shortcuts/main.json"),
        format!("shortcut for {app}"),
    )
    .unwrap();
}

#[test]
fn browser_and_native_bundles_contain_their_declared_apps() {
    let f = Fixture::new();
    let bundles = f.0.join("bundles");
    for app in [
        "calculator",
        "weather",
        "clock",
        "dashboard",
        "digits",
        "hardware_lab",
        "pixel_painter",
        "synth",
        "text_editor",
        "tile_merge",
        "serpent",
        "story_writer",
    ] {
        write_bundle(&bundles, app);
    }
    // The Debug shortcut follows the runtime named by `--native-runtime`, not
    // the host building the image; without the flag it follows the host.
    let host = if cfg!(unix) { "unix" } else { "windows" };
    for (profile, runtime, image_name) in [
        ("native", Some("unix"), "native-unix"),
        ("native", Some("windows"), "native-windows"),
        ("native", None, "native-host"),
        ("wasm", None, "wasm"),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fs_image"));
        command
            .arg(f.0.join(format!("{image_name}.img")))
            .arg("4194304")
            .args(["--bundle", profile, "--bundles-dir"])
            .arg(&bundles);
        if let Some(runtime) = runtime {
            command.args(["--native-runtime", runtime]);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = String::from_utf8_lossy(&output.stdout);
        // Only the page of the browser answers the requests of Dashboard.
        let dashboard = if profile == "wasm" { "dashboard," } else { "" };
        assert!(text.contains(&format!(
            "calculator,clock,{dashboard}digits,hardware_lab,pixel_painter,serpent,story_writer,synth,text_editor"
        )));
        let image = fs::read(f.0.join(format!("{image_name}.img"))).unwrap();
        let contains = |content: &[u8]| image.windows(content.len()).any(|bytes| bytes == content);
        assert!(text.contains(",tile_merge,"), "{image_name}");
        for app in [
            "digits",
            "hardware_lab",
            "serpent",
            "story_writer",
            "synth",
            "text_editor",
            "tile_merge",
        ] {
            for content in [
                format!("guest fixture for {app}"),
                format!("shortcut for {app}"),
                format!("manifest for {app}"),
            ] {
                assert!(contains(content.as_bytes()), "{image_name}: {content}");
            }
        }
        assert!(text.contains(",weather"), "{image_name}");
        assert!(contains(b"guest fixture for weather"), "{image_name}");
        assert!(contains(b"/applications/executables/activity"));
        assert!(contains(b"/applications/executables/terminal"));
        // Only the Unix native runtime registers the Debug executable and
        // its transport (see `src/main.rs`).
        assert_eq!(
            contains(b"/applications/executables/debug"),
            profile == "native" && runtime.unwrap_or(host) == "unix",
            "{image_name}: Debug shortcut"
        );
        assert!(contains(
            br#""name":"xila","url":"https://registry.xila.dev","root_key":"ed25519+slh-dsa-sha2-128s:g03hug8YWsYOhS9pogpnnsB58IOBHA0WAiygQxDNNB9BSetMbjvFESQI3nZr2nXZKAFaxScAfX3F0qLmjRTgAA==""#
        ));
    }
}

#[test]
fn native_runtime_is_rejected_outside_the_native_bundle() {
    let f = Fixture::new();
    let bundles = f.0.join("bundles");
    for app in ["calculator", "clock", "digits", "pixel_painter", "synth"] {
        write_bundle(&bundles, app);
    }
    let cases: [&[&str]; 3] = [
        &[
            "--bundle",
            "wasm",
            "--native-runtime",
            "unix",
            "--bundles-dir",
        ],
        &[
            "--bundle",
            "native",
            "--native-runtime",
            "linux",
            "--bundles-dir",
        ],
        &["--native-runtime", "unix", "--root"],
    ];
    for (index, arguments) in cases.into_iter().enumerate() {
        let image = f.0.join(format!("rejected-{index}.img"));
        let source = if arguments.contains(&"--root") {
            f.0.join("root")
        } else {
            bundles.clone()
        };
        let output = Command::new(env!("CARGO_BIN_EXE_fs_image"))
            .arg(&image)
            .arg("4194304")
            .args(arguments)
            .arg(source)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{arguments:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("native-runtime"),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!image.exists());
    }
}

#[test]
fn missing_bundle_is_an_error_without_output() {
    let f = Fixture::new();
    let bundles = f.0.join("bundles");
    for app in [
        "calculator",
        "clock",
        "dashboard",
        "digits",
        "hardware_lab",
        "pixel_painter",
        "serpent",
        "story_writer",
        "synth",
    ] {
        write_bundle(&bundles, app);
    }
    let output = Command::new(env!("CARGO_BIN_EXE_fs_image"))
        .arg(f.0.join("missing.img"))
        .arg("4194304")
        .args(["--bundle", "wasm", "--bundles-dir"])
        .arg(&bundles)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("missing bundle dev.xila.text-editor")
    );
    assert!(!f.0.join("missing.img").exists());
}

#[test]
fn optional_capacity_defaults_when_population_flags_follow_output() {
    let f = Fixture::new();
    let output = Command::new(env!("CARGO_BIN_EXE_fs_image"))
        .arg(f.0.join("default.img"))
        .arg("--root")
        .arg(f.0.join("root"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::metadata(f.0.join("default.img")).unwrap().len(),
        16 * 1024 * 1024
    );
}

#[cfg(unix)]
#[test]
fn unsupported_entries_and_non_utf8_names_are_rejected() {
    use std::os::unix::{ffi::OsStringExt, fs::PermissionsExt, net::UnixListener};
    let f = Fixture::new();
    let socket = f.0.join("root/socket");
    let listener = UnixListener::bind(&socket).unwrap();
    assert!(!f.build("socket.img").status.success());
    assert!(!f.0.join("socket.img").exists());
    drop(listener);
    fs::remove_file(socket).unwrap();
    let invalid =
        f.0.join("root")
            .join(std::ffi::OsString::from_vec(vec![0xff]));
    fs::write(&invalid, b"invalid path").unwrap();
    assert!(!f.build("utf8.img").status.success());
    assert!(!f.0.join("utf8.img").exists());
    fs::remove_file(invalid).unwrap();
    assert!(f.build("before.img").status.success());
    fs::set_permissions(
        f.0.join("root/applications/executables/example"),
        fs::Permissions::from_mode(0o444),
    )
    .unwrap();
    fs::File::open(f.0.join("root/applications/executables/example"))
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH)
        .unwrap();
    assert!(f.build("after.img").status.success());
    assert_eq!(
        fs::read(f.0.join("before.img")).unwrap(),
        fs::read(f.0.join("after.img")).unwrap()
    );
}

#[test]
fn both_profiles_require_the_digits_bundle() {
    let f = Fixture::new();
    let bundles = f.0.join("bundles");
    for app in [
        "calculator",
        "clock",
        "dashboard",
        "hardware_lab",
        "pixel_painter",
        "synth",
        "text_editor",
        "tile_merge",
        "serpent",
        "story_writer",
        "weather",
    ] {
        write_bundle(&bundles, app);
    }
    for profile in ["native", "wasm"] {
        let image = f.0.join(format!("missing-digits-{profile}.img"));
        let output = Command::new(env!("CARGO_BIN_EXE_fs_image"))
            .arg(&image)
            .arg("4194304")
            .args(["--bundle", profile, "--bundles-dir"])
            .arg(&bundles)
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "{profile} silently omitted Digits"
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("missing bundle dev.xila.digits"));
        assert!(!image.exists());
    }
}

const EXAMPLE_REPOSITORY: &str = r#"{"format_version":2,"name":"example","url":"https://packages.example.com","root_key":"ed25519+slh-dsa-sha2-128s:g03hug8YWsYOhS9pogpnnsB58IOBHA0WAiygQxDNNB9BSetMbjvFESQI3nZr2nXZKAFaxScAfX3F0qLmjRTgAA==","root_version":0,"index_version":0}"#;

fn build_with_repositories(f: &Fixture, image: &str, arguments: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_fs_image"))
        .current_dir(&f.0)
        .args([image, "1048576", "--layout", "raw"])
        .args(["--bundle", "headless", "--bundles-dir", "root"])
        .args(arguments)
        .output()
        .unwrap()
}

/// The content of a repository file of a raw image, if the image has it.
fn repository(image: &std::path::Path, name: &str) -> Option<Vec<u8>> {
    let path = format!("/configuration/system/packages/repositories/{name}.json");
    read_file(image, &path)
}

/// The content of a file of a raw image, if the image has it. The file must
/// not be longer than 1024 bytes.
fn read_file(image: &std::path::Path, path: &str) -> Option<Vec<u8>> {
    use file_system::{
        AccessFlags, BaseOperations, Context, FileSystemOperations, SynchronousOperations,
    };
    let drive: &'static tools_image::FileDrive = Box::leak(Box::new(
        tools_image::FileDrive::open_with_block_size(image, 4096)
            .unwrap()
            .with_flash_erase(),
    ));
    let file_system =
        little_fs::FileSystem::new(drive, little_fs::Options::new(256).set_block_cycles(500))
            .unwrap();
    let mut context = Context::new_empty();
    let found = file_system.lookup_file(&mut context, path.as_ref(), AccessFlags::Read.into());
    let content = found.is_ok().then(|| {
        let mut content = vec![0; 1024];
        let count = file_system
            .read_sync(&mut context, &mut content, 0)
            .unwrap();
        file_system.close(&mut context).unwrap();
        content.truncate(count);
        content
    });
    drop(file_system);
    drive.close();
    content
}

#[test]
fn root_adds_files_to_a_bundle() {
    let f = Fixture::new();
    fs::create_dir_all(f.0.join("added/system/accounts")).unwrap();
    fs::write(f.0.join("added/system/accounts/note"), b"added").unwrap();
    let output = build_with_repositories(&f, "added.img", &["--root", "added"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let image = f.0.join("added.img");
    assert_eq!(
        read_file(&image, "/system/accounts/note").unwrap(),
        b"added"
    );
    assert!(read_file(&image, "/system/accounts/.seed-pending").is_some());
    assert!(repository(&image, "xila").is_some());
}

#[test]
fn root_cannot_replace_a_file_of_a_bundle() {
    let f = Fixture::new();
    let path = "configuration/system/packages/repositories/xila.json";
    let file = f.0.join("added").join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, b"replacement").unwrap();
    let output = build_with_repositories(&f, "bad.img", &["--root", "added"]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains(&format!("/{path}")), "{error}");
    assert!(!f.0.join("bad.img").exists());
}

#[test]
fn repository_options_add_and_leave_out_registries() {
    let f = Fixture::new();
    fs::write(f.0.join("example.json"), EXAMPLE_REPOSITORY).unwrap();
    let second = EXAMPLE_REPOSITORY.replace("\"example\"", "\"second\"");
    fs::write(f.0.join("second.json"), &second).unwrap();
    for (image, arguments, xila) in [
        (
            "added.img",
            &[
                "--repository",
                "example.json",
                "--repository",
                "second.json",
            ][..],
            true,
        ),
        (
            "alone.img",
            &[
                "--no-xila-repository",
                "--repository",
                "example.json",
                "--repository",
                "second.json",
            ][..],
            false,
        ),
    ] {
        let output = build_with_repositories(&f, image, arguments);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let image = f.0.join(image);
        assert_eq!(repository(&image, "xila").is_some(), xila);
        assert_eq!(
            repository(&image, "example").unwrap(),
            EXAMPLE_REPOSITORY.as_bytes()
        );
        assert_eq!(repository(&image, "second").unwrap(), second.as_bytes());
    }
}

#[test]
fn repository_options_refuse_bad_files() {
    let f = Fixture::new();
    fs::create_dir(f.0.join("other")).unwrap();
    fs::write(f.0.join("example.json"), EXAMPLE_REPOSITORY).unwrap();
    fs::write(f.0.join("other/example.json"), EXAMPLE_REPOSITORY).unwrap();
    fs::write(f.0.join("renamed.json"), EXAMPLE_REPOSITORY).unwrap();
    fs::write(f.0.join("broken.json"), "{}").unwrap();
    fs::write(
        f.0.join("other/plain.json"),
        EXAMPLE_REPOSITORY
            .replace("\"example\"", "\"plain\"")
            .replace("https://", "http://"),
    )
    .unwrap();
    fs::write(
        f.0.join("xila.json"),
        EXAMPLE_REPOSITORY.replace("\"example\"", "\"xila\""),
    )
    .unwrap();
    for (arguments, message) in [
        (&["--repository", "absent.json"][..], "absent.json"),
        (&["--repository", "broken.json"], "invalid repository file"),
        (
            &["--repository", "other/plain.json"],
            "invalid repository file",
        ),
        (
            &["--repository", "renamed.json"],
            "must have the name example.json",
        ),
        (
            &[
                "--repository",
                "example.json",
                "--repository",
                "other/example.json",
            ],
            "two repository files",
        ),
        (&["--repository", "xila.json"], "two repository files"),
        (&["--repository"], "requires a file"),
    ] {
        let output = build_with_repositories(&f, "bad.img", arguments);
        assert!(!output.status.success(), "{arguments:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(message), "{arguments:?}: {error}");
        assert!(!f.0.join("bad.img").exists());
    }
    let output = Command::new(env!("CARGO_BIN_EXE_fs_image"))
        .arg(f.0.join("bad.img"))
        .arg("--no-xila-repository")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("require --bundle"));
}
