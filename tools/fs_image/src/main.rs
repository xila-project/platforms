//! Platforms' seed image builder: Platforms' profiles, shortcuts and
//! repositories over the image engine of `xila-project/tools`
//! (`xila-tools-image`). Cargo.lock pins that library with the firmware's Core,
//! so the images always match the Core revision that mounts them.
use std::{env, error::Error, fs, path::PathBuf, process};
use tools_image::{Geometry, Layout, Profile, ProfileFile};

tools_image::instantiate_global_allocator!();

/// Default block size of raw flash partition images (Espressif flash erase size).
const DEFAULT_RAW_BLOCK_SIZE: u32 = 4096;

fn main() {
    if let Err(error) = run() {
        eprintln!("fs_image: {error}");
        process::exit(1);
    }
}

fn parse_layout(value: &str) -> Result<Layout, Box<dyn Error>> {
    match value {
        "mbr" => Ok(Layout::Mbr),
        "raw" => Ok(Layout::Raw),
        _ => Err("--layout must be mbr or raw".into()),
    }
}

fn resolve_geometry(
    layout: Option<Layout>,
    block_size: Option<u32>,
) -> Result<Geometry, Box<dyn Error>> {
    let layout = layout.unwrap_or(Layout::Mbr);
    let geometry = match (layout, block_size) {
        (Layout::Mbr, None) => Geometry::MBR,
        (Layout::Raw, None) => Geometry::raw(DEFAULT_RAW_BLOCK_SIZE),
        (Layout::Mbr, Some(block_size)) => Geometry { layout, block_size },
        (Layout::Raw, Some(block_size)) => Geometry::raw(block_size),
    };
    geometry.validate()?;
    Ok(geometry)
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut arguments = env::args_os().skip(1).peekable();
    let output = arguments
        .next()
        .map(PathBuf::from)
        .ok_or("usage: fs_image <output-image> [size-bytes] (size defaults to 16777216)")?;
    let size = if arguments
        .peek()
        .is_some_and(|value| !value.to_string_lossy().starts_with("--"))
    {
        arguments.next().unwrap().to_string_lossy().parse::<u64>()?
    } else {
        tools_image::DEFAULT_SIZE
    };
    let mut root = None;
    let mut bundle = None;
    let mut bundles = None;
    let mut native_runtime = None;
    let mut layout = None;
    let mut block_size = None;
    let mut repositories = Vec::new();
    let mut without_xila_repository = false;
    while let Some(flag) = arguments.next() {
        match flag.to_str() {
            Some("--root") => {
                root = Some(PathBuf::from(
                    arguments.next().ok_or("--root requires a directory")?,
                ))
            }
            Some("--bundle") => bundle = Some(arguments.next().ok_or(
                "--bundle requires native, wasm, headless, esp32-2432s028r, nano-33-ble, wt32-sc01, wt32-sc01-plus or wt32-sc01-plus-clock",
            )?),
            Some("--bundles-dir") => {
                bundles = Some(PathBuf::from(
                    arguments
                        .next()
                        .ok_or("--bundles-dir requires a directory")?,
                ))
            }
            Some("--native-runtime") => {
                let value = arguments
                    .next()
                    .ok_or("--native-runtime requires unix or windows")?;
                native_runtime = Some(NativeRuntime::parse(
                    value.to_str().ok_or("invalid native runtime")?,
                )?)
            }
            Some("--layout") => {
                let value = arguments.next().ok_or("--layout requires mbr or raw")?;
                layout = Some(parse_layout(value.to_str().ok_or("invalid layout")?)?)
            }
            Some("--block-size") => {
                let value = arguments
                    .next()
                    .ok_or("--block-size requires a block size in bytes")?;
                block_size = Some(
                    value
                        .to_str()
                        .ok_or("invalid block size")?
                        .parse::<u32>()
                        .map_err(|_| "--block-size must be a positive integer")?,
                )
            }
            Some("--repository") => repositories.push(PathBuf::from(
                arguments.next().ok_or("--repository requires a file")?,
            )),
            Some("--no-xila-repository") => without_xila_repository = true,
            _ => return Err("unknown argument".into()),
        }
    }
    let geometry = resolve_geometry(layout, block_size)?;
    if bundle.is_none() && (without_xila_repository || !repositories.is_empty()) {
        return Err("--repository and --no-xila-repository require --bundle".into());
    }
    let output = match (bundle, bundles) {
        (Some(name), Some(directory)) => {
            let name = name.to_str().ok_or("invalid bundle")?;
            if native_runtime.is_some() && name != "native" {
                return Err("--native-runtime only applies to --bundle native".into());
            }
            let mut profile = profile(name, native_runtime.unwrap_or_else(NativeRuntime::host))?;
            configure_repositories(&mut profile, &repositories, without_xila_repository)?;
            let staging = tools_image::stage(&profile, &directory)?;
            seed_origins(staging.path(), &directory, &profile)?;
            seed_configuration(staging.path(), name)?;
            if matches!(name, "native" | "wt32-sc01-plus" | "wt32-sc01-plus-clock")
                && let Some(directory) = std::env::var_os("XILA_TRUST_ANCHORS_DIRECTORY")
            {
                seed_trust_anchors(staging.path(), std::path::Path::new(&directory))?;
            }
            // Last, so that no seeding step overwrites an added file.
            if let Some(directory) = &root {
                staging.add_directory(directory)?;
            }
            println!("Prepared {name} bundle: {}", profile.applications.join(","));
            tools_image::build_with(&output, size, Some(staging.path()), geometry)?
        }
        (None, None) if native_runtime.is_none() => {
            tools_image::build_with(&output, size, root.as_deref(), geometry)?
        }
        _ => {
            return Err(
                "use --root <directory>, or --bundle native|wasm|headless|esp32-2432s028r|nano-33-ble|wt32-sc01|wt32-sc01-plus|wt32-sc01-plus-clock --bundles-dir <directory> [--root <directory>] [--native-runtime unix|windows] [--layout mbr|raw] [--block-size <bytes>] [--repository <file>]... [--no-xila-repository]"
                    .into(),
            );
        }
    };
    match geometry.layout {
        Layout::Mbr => println!(
            "Verified Xila MBR, LittleFS contents and metadata: {} ({} bytes)",
            output.display(),
            size
        ),
        Layout::Raw => println!(
            "Verified raw LittleFS ({}-byte blocks), contents and metadata: {} ({} bytes)",
            geometry.block_size,
            output.display(),
            size
        ),
    }
    Ok(())
}

/// The host family of the native runtime that will mount a `native` image.
///
/// It is chosen by the caller, not by the machine building the image: an
/// image built on one host can be run by a native runtime on another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeRuntime {
    /// Linux or macOS: the native example mounts the Debug control transport.
    Unix,
    /// Windows: no Debug control transport.
    Windows,
}

impl NativeRuntime {
    fn parse(value: &str) -> Result<Self, Box<dyn Error>> {
        match value {
            "unix" => Ok(Self::Unix),
            "windows" => Ok(Self::Windows),
            _ => Err("--native-runtime must be unix or windows".into()),
        }
    }

    /// The default when the caller does not say: the build host's family.
    fn host() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Unix
        }
    }

    /// Whether the runtime provides `/devices/graphics/debug/transport`, which
    /// the Debug application needs (`examples/native/src/main.rs`).
    fn provides_debug_transport(self) -> bool {
        self == Self::Unix
    }
}

/// Platforms' seed profile: `native`, `wasm` (the browser profile),
/// `headless`, `esp32-2432s028r`, `nano-33-ble`, `wt32-sc01`, `wt32-sc01-plus` or `wt32-sc01-plus-clock`, a
/// single-application WT32-SC01 Plus that boots into the Clock
/// ([`startup_configuration`]).
/// `native_runtime` only affects the `native` profile.
fn profile(name: &str, native_runtime: NativeRuntime) -> Result<Profile, Box<dyn Error>> {
    let wt32_shortcuts = include_str!("../profiles/wt32-native-shortcuts.txt");
    let (applications, shortcuts) = match name {
        "native" => (
            include_str!("../profiles/native.txt"),
            include_str!("../profiles/native-shortcuts.txt"),
        ),
        "wasm" => (
            include_str!("../profiles/browser.txt"),
            include_str!("../profiles/browser-shortcuts.txt"),
        ),
        // No graphical application: the registry and the time setting only.
        "headless" | "nano-33-ble" => ("", ""),
        // No WebAssembly application: those of the WT32-SC01 need PSRAM.
        "esp32-2432s028r" => ("", wt32_shortcuts),
        "wt32-sc01" => (include_str!("../profiles/wt32-sc01.txt"), wt32_shortcuts),
        "wt32-sc01-plus" => (
            include_str!("../profiles/wt32-sc01-plus.txt"),
            wt32_shortcuts,
        ),
        // The native application shortcuts stay, for the graphical shell that
        // starts if the Clock cannot.
        "wt32-sc01-plus-clock" => (
            include_str!("../profiles/wt32-sc01-plus-clock.txt"),
            wt32_shortcuts,
        ),
        _ => {
            return Err(
                "bundle must be native, wasm, headless, esp32-2432s028r, nano-33-ble, wt32-sc01, wt32-sc01-plus or wt32-sc01-plus-clock"
                    .into(),
            );
        }
    };
    // Native applications are linked into the runtime; only their shortcuts
    // are seeded. The Debug application needs the control transport of the
    // runtime that will mount the image, not of the host building it.
    let shortcuts = Profile::parse_list(shortcuts)?
        .into_iter()
        .filter(|name| native_runtime.provides_debug_transport() || name != "debug")
        .map(|name| {
            Ok(ProfileFile {
                content: native_shortcut(&name)
                    .ok_or("unknown native application")?
                    .as_bytes()
                    .to_vec(),
                name: format!("{name}.json"),
            })
        })
        .collect::<Result<_, Box<dyn Error>>>()?;
    Ok(Profile {
        name: name.into(),
        applications: Profile::parse_list(applications)?,
        shortcuts,
        // The official registry, trusted by its root key (fingerprint
        // f43a eae1 24d3 19fd 6a4e 9bfd e519 b518), so `package install` works
        // without a trust prompt. `root_version` is the version of the root
        // that this key signed: a device follows the later versions from it.
        // Change the two together.
        repositories: vec![ProfileFile {
            name: "xila.json".into(),
            content: include_bytes!("../repositories/xila.json").to_vec(),
        }],
    })
}

/// Apply `--no-xila-repository` and `--repository` to the repositories of a
/// profile. Each file is checked with the decoder of the installer, which also
/// refuses a URL that is not HTTPS. The installer reads no repository at all if
/// one file is invalid or if a file name does not agree with its `name`.
fn configure_repositories(
    profile: &mut Profile,
    files: &[PathBuf],
    without_xila_repository: bool,
) -> Result<(), Box<dyn Error>> {
    if without_xila_repository {
        profile.repositories.retain(|file| file.name != "xila.json");
    }
    for path in files {
        let content = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let repository = package_manifest::decode_repository(&content)
            .map_err(|error| format!("invalid repository file {}: {error:?}", path.display()))?;
        let name = format!("{}.json", repository.name);
        if path.file_name() != Some(name.as_ref()) {
            return Err(format!(
                "repository file {} must have the name {name}",
                path.display()
            )
            .into());
        }
        if profile.repositories.iter().any(|file| file.name == name) {
            return Err(format!("two repository files have the name {name}").into());
        }
        profile.repositories.push(ProfileFile { name, content });
    }
    Ok(())
}

/// Write the UTC time zone setting into the profile's staging directory.
/// For the Clock profile, also write the startup configuration and its account.
fn seed_configuration(staging: &std::path::Path, name: &str) -> Result<(), Box<dyn Error>> {
    if let Some(configuration) = startup_configuration(name)? {
        fs::write(
            staging.join(&startup_application::CONFIGURATION_PATH[1..]),
            configuration,
        )?;
        println!(
            "Seeded the startup application in {}",
            startup_application::CONFIGURATION_PATH
        );
    }
    if name == "wt32-sc01-plus-clock" {
        // A nonempty hash prevents first-password setup. No SHA-512 digest
        // in hexadecimal can match "!". The startup application creates the
        // account's private home before it takes the account's identity.
        fs::write(
            staging.join("system/accounts/users/clock"),
            include_bytes!("../profiles/wt32-sc01-plus-clock-user.json"),
        )?;
        fs::write(
            staging.join("system/accounts/groups/clock"),
            include_bytes!("../profiles/wt32-sc01-plus-clock-group.json"),
        )?;
    }
    fs::write(
        staging.join(&local_time::CONFIGURATION_PATH[1..]),
        local_time::Setting::utc().to_json(),
    )?;
    println!("Seeded UTC in {}", local_time::CONFIGURATION_PATH);
    Ok(())
}

/// Copy the origin record of each seeded application, which
/// `tools/prepare_seed.py` writes for a released archive. With this record, the
/// package installer upgrades the application from its repository and with its
/// pinned key. A locally built bundle has no record.
fn seed_origins(
    staging: &std::path::Path,
    bundles: &std::path::Path,
    profile: &Profile,
) -> Result<(), Box<dyn Error>> {
    let mut count = 0;
    for application in &profile.applications {
        let name = format!("{}.json", tools_image::package_identifier(application));
        let source = bundles.join("origins").join(&name);
        if source.try_exists()? {
            let destination = staging.join("configuration/system/packages/installed");
            fs::copy(source, destination.join(name))?;
            count += 1;
        }
    }
    println!("Seeded {count} package origins");
    Ok(())
}

/// Copy pre-signed trust anchor files into the image.
fn seed_trust_anchors(
    staging: &std::path::Path,
    source: &std::path::Path,
) -> Result<(), Box<dyn Error>> {
    let destination = staging.join("system/trust/anchors");
    fs::create_dir_all(&destination)?;
    let mut count = 0;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_str().ok_or("invalid trust anchor file name")?;
        if name.len() != 64
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || !entry.file_type()?.is_file()
            || !(85..=4096).contains(&entry.metadata()?.len())
        {
            return Err(format!("invalid trust anchor file {name}").into());
        }
        fs::copy(entry.path(), destination.join(name))?;
        count += 1;
    }
    if count == 0 {
        return Err("the trust anchor directory is empty".into());
    }
    Ok(())
}

/// The startup configuration that a profile seeds at
/// `/configuration/system/startup.json`, if any: the device then boots into
/// that application instead of the graphical shell. It is checked with the
/// firmware's parser, so an image never carries one the firmware rejects.
fn startup_configuration(name: &str) -> Result<Option<&'static str>, Box<dyn Error>> {
    let configuration = match name {
        "wt32-sc01-plus-clock" => include_str!("../profiles/wt32-sc01-plus-clock-startup.json"),
        _ => return Ok(None),
    };
    startup_application::Configuration::parse(configuration)
        .map_err(|error| format!("invalid startup configuration of {name}: {error}"))?;
    Ok(Some(configuration))
}

fn native_shortcut(name: &str) -> Option<&'static str> {
    Some(match name {
        "activity" => include_str!("../shortcuts/activity.json"),
        "debug" => include_str!("../shortcuts/debug.json"),
        "file_manager" => include_str!("../shortcuts/file_manager.json"),
        "settings" => include_str!("../shortcuts/settings.json"),
        "terminal" => include_str!("../shortcuts/terminal.json"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_seed_their_shortcuts_and_the_official_registry() {
        for name in ["native", "wasm"] {
            let profile = profile(name, NativeRuntime::host()).unwrap();
            assert!(profile.applications.contains(&"digits".to_owned()));
            assert!(
                profile
                    .shortcuts
                    .iter()
                    .any(|shortcut| shortcut.name == "terminal.json")
            );
            assert_eq!(profile.repositories[0].name, "xila.json");
        }
        assert!(
            profile("native", NativeRuntime::host())
                .unwrap()
                .applications
                .contains(&"weather".to_owned())
        );
        assert!(profile("other", NativeRuntime::host()).is_err());
    }

    #[test]
    fn the_official_repository_names_the_root_version_of_its_key() {
        let profile = profile("headless", NativeRuntime::host()).unwrap();
        let repository =
            package_manifest::decode_repository(&profile.repositories[0].content).unwrap();
        assert!(
            repository
                .root_key
                .starts_with("ed25519+slh-dsa-sha2-128s:g03hug8Y")
        );
        // This key signed root.json of version 3 of registry.xila.dev.
        assert_eq!(repository.root_version, 3);
    }

    #[test]
    fn headless_profile_seeds_only_the_official_registry() {
        let profile = profile("headless", NativeRuntime::host()).unwrap();
        assert!(profile.applications.is_empty());
        assert!(profile.shortcuts.is_empty());
        assert_eq!(profile.repositories[0].name, "xila.json");
    }

    #[test]
    fn esp32_2432s028r_profile_seeds_the_native_application_shortcuts_only() {
        let board = profile("esp32-2432s028r", NativeRuntime::host()).unwrap();
        let wt32 = profile("wt32-sc01", NativeRuntime::host()).unwrap();
        assert!(board.applications.is_empty());
        let names = |profile: &Profile| -> Vec<String> {
            let shortcuts = profile.shortcuts.iter();
            shortcuts.map(|shortcut| shortcut.name.clone()).collect()
        };
        assert_eq!(names(&board), names(&wt32));
    }

    #[test]
    fn wt32_sc01_profile_seeds_the_native_application_shortcuts() {
        let profile = profile("wt32-sc01", NativeRuntime::host()).unwrap();
        assert_eq!(
            profile.applications,
            ["calculator", "digits", "hardware_lab"]
        );
        let shortcut_names: Vec<&str> = profile
            .shortcuts
            .iter()
            .map(|shortcut| shortcut.name.as_str())
            .collect();
        assert_eq!(
            shortcut_names,
            [
                "activity.json",
                "file_manager.json",
                "settings.json",
                "terminal.json",
            ]
        );
        assert_eq!(profile.repositories[0].name, "xila.json");
    }

    #[test]
    fn wt32_sc01_profile_fits_the_storage_partition() {
        use std::fs;

        let profile = profile("wt32-sc01", NativeRuntime::host()).unwrap();
        let storage = include_str!("../../../examples/boards/wt32-sc01/layout.toml")
            .split("[[partition]]")
            .find(|partition| partition.contains("name = \"storage\""))
            .unwrap();
        let capacity = storage
            .lines()
            .find_map(|line| line.strip_prefix("size = \"0x"))
            .and_then(|value| value.strip_suffix('"'))
            .and_then(|value| usize::from_str_radix(value, 16).ok())
            .unwrap();
        assert_eq!(capacity, 0xD0000);
        assert_eq!(
            profile.applications,
            ["calculator", "digits", "hardware_lab"]
        );
        assert_eq!(profile.shortcuts.len(), 4);

        // Next to the test executable, in the target directory: `/tmp` can be a
        // small RAM file system.
        let root = env::current_exe()
            .unwrap()
            .with_file_name(format!("xila-fs-image-classic-test-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        let bundles = root.join("bundles");
        for application in &profile.applications {
            let bundle = bundles.join(format!("dev.xila.{}", application.replace('_', "-")));
            fs::create_dir_all(bundle.join(".xila")).unwrap();
            fs::create_dir_all(bundle.join("executables")).unwrap();
            fs::write(bundle.join(".xila/manifest.json"), b"{}").unwrap();
            fs::create_dir(bundle.join("shortcuts")).unwrap();
            fs::write(bundle.join("shortcuts/main.json"), b"{}").unwrap();
            fs::write(
                bundle.join(format!("executables/{application}.wasm")),
                b"\0asm",
            )
            .unwrap();
        }
        let staging = tools_image::stage(&profile, &bundles).unwrap();
        let image = root.join("storage.img");
        tools_image::build_with(
            &image,
            capacity as u64,
            Some(staging.path()),
            Geometry::raw(4096),
        )
        .unwrap();
        assert_eq!(fs::metadata(image).unwrap().len(), capacity as u64);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn seeds_the_origins_of_the_applications_in_the_profile() {
        use std::fs;

        let root = env::current_exe()
            .unwrap()
            .with_file_name(format!("xila-fs-image-origins-test-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        let bundles = root.join("bundles");
        fs::create_dir_all(bundles.join("origins")).unwrap();
        for name in ["dev.xila.pixel-painter", "dev.xila.other"] {
            fs::write(bundles.join(format!("origins/{name}.json")), name).unwrap();
        }
        let staging = root.join("staging");
        let installed = staging.join("configuration/system/packages/installed");
        fs::create_dir_all(&installed).unwrap();
        let profile = Profile {
            applications: vec!["clock".into(), "pixel_painter".into()],
            ..Profile::default()
        };
        // The clock is a local bundle without a record.
        seed_origins(&staging, &bundles, &profile).unwrap();
        let names: Vec<_> = fs::read_dir(&installed)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["dev.xila.pixel-painter.json"]);
        assert_eq!(
            fs::read(installed.join("dev.xila.pixel-painter.json")).unwrap(),
            b"dev.xila.pixel-painter"
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn has_debug_shortcut(name: &str, runtime: NativeRuntime) -> bool {
        profile(name, runtime)
            .unwrap()
            .shortcuts
            .iter()
            .any(|shortcut| shortcut.name == "debug.json")
    }

    #[test]
    fn debug_shortcut_follows_the_native_runtime_not_the_build_host() {
        assert!(has_debug_shortcut("native", NativeRuntime::Unix));
        assert!(!has_debug_shortcut("native", NativeRuntime::Windows));
        for runtime in [NativeRuntime::Unix, NativeRuntime::Windows] {
            assert!(!has_debug_shortcut("wasm", runtime));
        }
    }

    #[test]
    fn native_runtime_names_are_explicit() {
        assert_eq!(NativeRuntime::parse("unix").unwrap(), NativeRuntime::Unix);
        assert_eq!(
            NativeRuntime::parse("windows").unwrap(),
            NativeRuntime::Windows
        );
        assert!(NativeRuntime::parse("linux").is_err());
        assert_eq!(NativeRuntime::host() == NativeRuntime::Unix, cfg!(unix));
    }

    #[test]
    fn geometry_resolution_matches_layout_defaults_and_rejects_invalid_values() {
        assert_eq!(resolve_geometry(None, None).unwrap(), Geometry::MBR);
        assert_eq!(
            resolve_geometry(Some(Layout::Raw), None).unwrap(),
            Geometry::raw(4096)
        );
        assert_eq!(
            resolve_geometry(Some(Layout::Raw), Some(512)).unwrap(),
            Geometry::raw(512)
        );
        assert!(resolve_geometry(Some(Layout::Mbr), Some(4096)).is_err());
        assert!(resolve_geometry(Some(Layout::Raw), Some(3000)).is_err());
        assert!(parse_layout("other").is_err());
    }

    #[test]
    fn wt32_sc01_plus_profile_and_raw_image_carry_bundles_shortcuts_registry_and_seed_marker() {
        use file_system::{
            AccessFlags, AttributeFlags, Attributes, BaseOperations, Context, FileSystemOperations,
            Permissions,
        };
        use std::fs;

        let board_profile = profile("wt32-sc01-plus", NativeRuntime::Unix).unwrap();
        let browser_profile = profile("wasm", NativeRuntime::Unix).unwrap();
        // Only the page of the browser answers the requests of Dashboard.
        let mut browser_applications = browser_profile.applications;
        browser_applications.retain(|name| name != "dashboard");
        assert_eq!(board_profile.applications, browser_applications);
        let shortcut_names: Vec<&str> = board_profile
            .shortcuts
            .iter()
            .map(|file| file.name.as_str())
            .collect();
        assert_eq!(
            shortcut_names,
            [
                "activity.json",
                "file_manager.json",
                "settings.json",
                "terminal.json",
            ]
        );
        assert_eq!(board_profile.repositories[0].name, "xila.json");

        let root = env::temp_dir().join(format!("xila-fs-image-wt32-test-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        let bundles = root.join("bundles");
        for application in &board_profile.applications {
            let bundle = bundles.join(format!("dev.xila.{}", application.replace('_', "-")));
            let executable = format!("{application}.wasm");
            fs::create_dir_all(bundle.join(".xila")).unwrap();
            fs::create_dir_all(bundle.join("executables")).unwrap();
            fs::write(bundle.join(".xila/manifest.json"), b"{}").unwrap();
            fs::create_dir(bundle.join("shortcuts")).unwrap();
            fs::write(bundle.join("shortcuts/main.json"), b"{}").unwrap();
            fs::write(bundle.join("executables").join(executable), b"\0asm").unwrap();
        }

        let image_path = root.join("storage.img");
        let layout = include_str!("../../../examples/boards/wt32-sc01-plus/layout.toml");
        let storage = layout
            .split("[[partition]]")
            .find(|partition| partition.contains("name = \"storage\""))
            .unwrap();
        let partition_size = storage
            .lines()
            .find_map(|line| line.trim().strip_prefix("size = "))
            .unwrap()
            .trim_matches('\"')
            .strip_prefix("0x")
            .unwrap();
        let partition_size = u64::from_str_radix(partition_size, 16).unwrap();
        let geometry = Geometry::raw(4096);
        let staging = tools_image::stage(&board_profile, &bundles).unwrap();
        tools_image::build_with(&image_path, partition_size, Some(staging.path()), geometry)
            .unwrap();
        drop(staging);

        let image_bytes = fs::read(&image_path).unwrap();
        assert_eq!(image_bytes.len() as u64, partition_size);
        assert_ne!(image_bytes[510..512], [0x55, 0xAA]);

        let drive: &'static tools_image::FileDrive = Box::leak(Box::new(
            tools_image::FileDrive::open_with_block_size(&image_path, 4096)
                .unwrap()
                .with_flash_erase(),
        ));
        let file_system =
            little_fs::FileSystem::new(drive, little_fs::Options::new(256).set_block_cycles(500))
                .unwrap();

        let read_file = |path: &str| -> Vec<u8> {
            let mut context = Context::new_empty();
            file_system
                .lookup_file(&mut context, path.as_ref(), AccessFlags::Read.into())
                .unwrap();
            let mut output = Vec::new();
            let mut chunk = [0u8; 256];
            loop {
                let count = file_system
                    .read_sync(&mut context, &mut chunk, output.len() as u64)
                    .unwrap();
                if count == 0 {
                    break;
                }
                output.extend_from_slice(&chunk[..count]);
            }
            file_system.close(&mut context).unwrap();
            output
        };

        assert_eq!(
            read_file("/system/accounts/.seed-pending"),
            b"xila-seed-v1\n"
        );
        assert!(
            !read_file("/configuration/shared/applications/shortcuts/activity.json").is_empty()
        );
        assert!(
            !read_file("/configuration/shared/applications/shortcuts/file_manager.json").is_empty()
        );
        assert!(
            !read_file("/configuration/shared/applications/shortcuts/settings.json").is_empty()
        );
        assert!(
            !read_file("/configuration/shared/applications/shortcuts/terminal.json").is_empty()
        );
        assert!(!read_file("/configuration/system/packages/repositories/xila.json").is_empty());
        for application in &board_profile.applications {
            let package = application.replace('_', "-");
            assert_eq!(
                read_file(&format!(
                    "/applications/bundles/dev.xila.{package}/executables/{application}.wasm"
                )),
                b"\0asm"
            );
        }
        for (path, mode) in [
            ("/system/accounts", 0o700),
            ("/system/accounts/.seed-pending", 0o644),
            (
                "/configuration/shared/applications/shortcuts/activity.json",
                0o644,
            ),
            (
                "/applications/bundles/dev.xila.calculator/executables/calculator.wasm",
                0o644,
            ),
        ] {
            let mut attributes = Attributes::new().set_mask(AttributeFlags::all());
            file_system
                .get_attributes(path.as_ref(), &mut attributes)
                .unwrap();
            assert_eq!(
                attributes.get_permissions(),
                Permissions::from_octal(mode).as_ref(),
                "{path}"
            );
            assert_eq!(
                attributes.get_user(),
                Some(&users::UserIdentifier::ROOT),
                "{path}"
            );
            assert_eq!(
                attributes.get_group(),
                Some(&users::GroupIdentifier::ROOT),
                "{path}"
            );
        }

        let mut missing_debug = Context::new_empty();
        assert!(
            file_system
                .lookup_file(
                    &mut missing_debug,
                    "/configuration/shared/applications/shortcuts/debug.json".as_ref(),
                    AccessFlags::Read.into()
                )
                .is_err()
        );

        drop(file_system);
        drive.close();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn only_the_clock_profile_boots_into_an_application() {
        use file_system::{
            AccessFlags, AttributeFlags, Attributes, BaseOperations, Context, FileSystemOperations,
            Permissions,
        };
        use std::fs;

        for name in ["native", "wasm", "wt32-sc01-plus"] {
            assert_eq!(startup_configuration(name).unwrap(), None, "{name}");
        }
        let configuration = startup_configuration("wt32-sc01-plus-clock")
            .unwrap()
            .unwrap();
        assert_eq!(
            startup_application::Configuration::parse(configuration).unwrap(),
            startup_application::Configuration {
                program: startup_application::Program::Shortcut("dev.xila.clock/main".into()),
                user: "clock".into(),
            }
        );
        let clock_profile = profile("wt32-sc01-plus-clock", NativeRuntime::Unix).unwrap();
        assert_eq!(clock_profile.applications, ["clock"]);
        assert_eq!(
            clock_profile.shortcuts,
            profile("wt32-sc01-plus", NativeRuntime::Unix)
                .unwrap()
                .shortcuts
        );

        // The image the firmware mounts holds the configuration, root's and
        // writable by root only, as the firmware requires.
        let root = env::temp_dir().join(format!("xila-fs-image-clock-test-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        let bundle = root.join("bundles/dev.xila.clock");
        fs::create_dir_all(bundle.join(".xila")).unwrap();
        fs::create_dir_all(bundle.join("executables")).unwrap();
        fs::write(bundle.join(".xila/manifest.json"), b"{}").unwrap();
        fs::create_dir(bundle.join("shortcuts")).unwrap();
        fs::write(bundle.join("shortcuts/main.json"), b"{}").unwrap();
        fs::write(bundle.join("executables/clock.wasm"), b"\0asm").unwrap();
        let standard_profile = profile("wt32-sc01", NativeRuntime::Unix).unwrap();
        for name in &standard_profile.applications {
            let bundle = root.join(format!("bundles/dev.xila.{}", name.replace('_', "-")));
            fs::create_dir_all(bundle.join(".xila")).unwrap();
            fs::create_dir_all(bundle.join("executables")).unwrap();
            fs::write(bundle.join(".xila/manifest.json"), b"{}").unwrap();
            fs::create_dir(bundle.join("shortcuts")).unwrap();
            fs::write(bundle.join("shortcuts/main.json"), b"{}").unwrap();
            fs::write(bundle.join(format!("executables/{name}.wasm")), b"\0asm").unwrap();
        }
        let standard = tools_image::stage(&standard_profile, &root.join("bundles")).unwrap();
        seed_configuration(standard.path(), "wt32-sc01").unwrap();
        for path in [
            "system/accounts/users/clock",
            "system/accounts/groups/clock",
        ] {
            assert!(!standard.path().join(path).exists(), "{path}");
        }

        let staging = tools_image::stage(&clock_profile, &root.join("bundles")).unwrap();
        seed_configuration(staging.path(), "wt32-sc01-plus-clock").unwrap();
        let image_path = root.join("storage.img");
        tools_image::build_with(
            &image_path,
            2 * 1024 * 1024,
            Some(staging.path()),
            Geometry::raw(4096),
        )
        .unwrap();
        drop(staging);

        let drive: &'static tools_image::FileDrive = Box::leak(Box::new(
            tools_image::FileDrive::open_with_block_size(&image_path, 4096)
                .unwrap()
                .with_flash_erase(),
        ));
        let file_system =
            little_fs::FileSystem::new(drive, little_fs::Options::new(256).set_block_cycles(500))
                .unwrap();
        // All seeded records must be writable only by root.
        let read = |path: &str| {
            let mut context = Context::new_empty();
            file_system
                .lookup_file(&mut context, path.as_ref(), AccessFlags::Read.into())
                .unwrap();
            let mut content = vec![0; 1024];
            let count = file_system
                .read_sync(&mut context, &mut content, 0)
                .unwrap();
            file_system.close(&mut context).unwrap();
            content.truncate(count);
            let mut attributes = Attributes::new().set_mask(AttributeFlags::all());
            file_system
                .get_attributes(path.as_ref(), &mut attributes)
                .unwrap();
            assert_eq!(
                attributes.get_permissions(),
                Permissions::from_octal(0o644).as_ref()
            );
            assert_eq!(attributes.get_user(), Some(&users::UserIdentifier::ROOT));
            content
        };
        assert_eq!(
            read(startup_application::CONFIGURATION_PATH),
            configuration.as_bytes()
        );
        assert_eq!(
            read("/system/accounts/users/clock"),
            b"{\"version\":1,\"identifier\":1001,\"name\":\"clock\",\"primary_group\":1001,\"home\":\"/users/clock\",\"hash\":\"!\",\"salt\":\"\"}\n"
        );
        assert_eq!(
            read("/system/accounts/groups/clock"),
            b"{\"identifier\":1001,\"name\":\"clock\",\"users\":[]}\n"
        );
        for path in ["/system/accounts/users", "/system/accounts/groups"] {
            let mut attributes = Attributes::new().set_mask(AttributeFlags::all());
            file_system
                .get_attributes(path.as_ref(), &mut attributes)
                .unwrap();
            assert_eq!(
                attributes.get_permissions(),
                Permissions::from_octal(0o700).as_ref(),
                "{path}"
            );
            assert_eq!(attributes.get_user(), Some(&users::UserIdentifier::ROOT));
        }
        let time_zone = read(local_time::CONFIGURATION_PATH);
        assert_eq!(
            local_time::Setting::from_json(core::str::from_utf8(&time_zone).unwrap()),
            Some(local_time::Setting::utc())
        );

        drop(file_system);
        drive.close();
        let _ = fs::remove_dir_all(&root);
    }
}
