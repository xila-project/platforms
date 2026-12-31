//! Minimal headless runner for Xila executables.

// Warn on public items of this binary that nothing uses (platforms#420).
#![warn(dead_code_pub_in_binary)]

use std::{
    env,
    path::PathBuf,
    process,
    string::{String, ToString},
    sync::atomic::{AtomicI32, Ordering},
    vec::Vec,
};

#[cfg(feature = "log-ring")]
use system::Device;
use system::{Program, Stage, Start, Step, System};
use xila::{
    executable::{self, Standard},
    file_system::{Path, PathOwned, Permissions},
    task, users,
};

#[path = "../host.rs"]
mod host;
#[path = "../native_executables.rs"]
mod native_executables;
#[path = "../storage.rs"]
mod storage;

static TASK_MANAGER: xila::task::Manager = xila::task::Manager::new();
static SHUTDOWN_SIGNAL: AtomicI32 = AtomicI32::new(0);

#[cfg(unix)]
unsafe extern "C" {
    fn signal(signal: i32, handler: usize) -> usize;
}

#[cfg(unix)]
extern "C" fn handle_signal(signal: i32) {
    SHUTDOWN_SIGNAL.store(signal, Ordering::Relaxed);
    wasm::request_shutdown();
}

#[cfg(unix)]
fn install_signal_handlers() -> Result<(), String> {
    // POSIX SIGINT=2, SIGTERM=15, and SIG_ERR=(void *)-1.
    for signal_number in [2, 15] {
        // SAFETY: this callback only writes lock-free atomics.
        let previous = unsafe { signal(signal_number, handle_signal as *const () as usize) };
        if previous == usize::MAX {
            return Err(format!(
                "failed to install handler for signal {signal_number}"
            ));
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn install_signal_handlers() -> Result<(), String> {
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MountSpec {
    host: PathBuf,
    xila: String,
    read_only: bool,
    uid: u16,
    gid: u16,
    file_mode: u16,
    directory_mode: u16,
}

#[derive(Debug, PartialEq, Eq)]
struct Config {
    disk: PathBuf,
    seed: PathBuf,
    mounts: Vec<MountSpec>,
    environment: Vec<(String, String)>,
    shell: bool,
    executable: String,
    arguments: Vec<String>,
}

const WASM_EXECUTABLE: &str = "/applications/executables/wasm";
const SHELL_EXECUTABLE: &str = "/applications/executables/command_line_shell";

const USAGE: &str = concat!(
    "Usage:\n",
    "  xila-runtime run [OPTIONS] -- <Xila executable> [arguments...]\n",
    "  xila-runtime shell [OPTIONS]\n\n",
    "Options: [--disk PATH] [--seed PATH] [--network=none]\n",
    "  [--mount host=PATH,xila=PATH,ro|rw[,uid=N,gid=N,file_mode=OCTAL,directory_mode=OCTAL]]\n",
    "  [--env KEY=VALUE]...\n\n",
    "The shell reuses Xila's command-line shell and requires stdin for login.\n",
    "Host directories are available only through explicit mounts; networking is disabled.",
);

fn parse_mount(value: &str) -> Result<MountSpec, String> {
    let mut host = None;
    let mut xila = None;
    let mut read_only = false;
    let mut uid = 0;
    let mut gid = 0;
    let mut file_mode = 0o644;
    let mut directory_mode = 0o755;
    let mut access_seen = false;

    for field in value.split(',') {
        let (key, value) = field
            .split_once('=')
            .map(|(key, value)| (Some(key), Some(value)))
            .unwrap_or((None, None));
        match (key, value, field) {
            (Some("host"), Some(path), _)
                if PathBuf::from(path).is_absolute() && host.is_none() =>
            {
                host = Some(PathBuf::from(path));
            }
            (Some("xila"), Some(path), _)
                if is_valid_vfs_path(path) && path != "/" && xila.is_none() =>
            {
                xila = Some(path.to_string())
            }
            (None, None, "ro") if !access_seen => {
                read_only = true;
                access_seen = true;
            }
            (None, None, "rw") if !access_seen => {
                read_only = false;
                access_seen = true;
            }
            (Some("uid"), Some(value), _) => uid = parse_u16(value, "uid")?,
            (Some("gid"), Some(value), _) => gid = parse_u16(value, "gid")?,
            (Some("file_mode"), Some(value), _) => {
                file_mode = parse_octal_mode(value, "file_mode")?
            }
            (Some("directory_mode"), Some(value), _) => {
                directory_mode = parse_octal_mode(value, "directory_mode")?
            }
            _ => return Err(format!("invalid mount field: {field}")),
        }
    }

    Ok(MountSpec {
        host: host.ok_or_else(|| "mount requires an absolute host=PATH".to_string())?,
        xila: xila.ok_or_else(|| "mount requires xila=/PATH".to_string())?,
        read_only,
        uid,
        gid,
        file_mode,
        directory_mode,
    })
}

/// Options of the Wasm host that take a separate value.
const WASM_OPTIONS_WITH_VALUE: [&str; 3] = ["-s", "--stack-size", "--instruction-limit"];

/// Separates the Wasm host options and the module path from the guest arguments with `--`,
/// as the Wasm host expects. Host options such as `--developer-mode` may precede the path.
fn separate_guest_arguments(arguments: &mut Vec<String>) {
    let mut index = 0;
    while index < arguments.len() {
        let argument = arguments[index].as_str();
        if argument == "--" {
            return;
        }
        if !argument.starts_with('-') {
            if arguments.get(index + 1).is_some_and(|next| next != "--") {
                arguments.insert(index + 1, "--".to_string());
            }
            return;
        }
        index += if WASM_OPTIONS_WITH_VALUE.contains(&argument) {
            2
        } else {
            1
        };
    }
}

fn parse_u16(value: &str, name: &str) -> Result<u16, String> {
    value
        .parse()
        .map_err(|_| format!("{name} must be an integer from 0 to 65535"))
}

fn parse_octal_mode(value: &str, name: &str) -> Result<u16, String> {
    let digits = value.strip_prefix("0o").unwrap_or(value);
    u16::from_str_radix(digits, 8)
        .ok()
        .filter(|mode| *mode <= 0o777)
        .ok_or_else(|| format!("{name} must be an octal mode from 000 to 777"))
}

fn parse_args<I, S>(arguments: I) -> Result<Config, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut arguments = arguments
        .into_iter()
        .map(|argument| argument.as_ref().to_string());
    let command = arguments.next().ok_or_else(|| USAGE.to_string())?;
    let shell = match command.as_str() {
        "run" => false,
        "shell" => true,
        _ => return Err(USAGE.to_string()),
    };

    let mut disk = PathBuf::from("/var/lib/xila/drive.img");
    let mut seed = PathBuf::from("/usr/share/xila/base.img");
    let mut mounts = Vec::new();
    let mut environment = Vec::new();
    let mut app = None;
    let mut app_arguments = Vec::new();
    let mut arguments = arguments.peekable();
    while let Some(argument) = arguments.next() {
        if argument == "--" {
            if shell {
                return Err(format!(
                    "shell does not accept an executable or arguments\n{USAGE}"
                ));
            }
            app = arguments.next();
            app_arguments.extend(arguments);
            break;
        }
        if let Some(value) = argument.strip_prefix("--disk=") {
            disk = PathBuf::from(value);
        } else if argument == "--disk" {
            disk = PathBuf::from(arguments.next().ok_or("--disk requires a path")?);
        } else if let Some(value) = argument.strip_prefix("--seed=") {
            seed = PathBuf::from(value);
        } else if argument == "--seed" {
            seed = PathBuf::from(arguments.next().ok_or("--seed requires a path")?);
        } else if let Some(value) = argument.strip_prefix("--mount=") {
            mounts.push(parse_mount(value)?);
        } else if argument == "--mount" {
            mounts.push(parse_mount(
                &arguments.next().ok_or("--mount requires a value")?,
            )?);
        } else if let Some(value) = argument.strip_prefix("--env=") {
            environment.push(parse_environment(value)?);
        } else if argument == "--env" {
            environment.push(parse_environment(
                &arguments.next().ok_or("--env requires KEY=VALUE")?,
            )?);
        } else if argument == "--network=none"
            || argument == "--network" && arguments.peek().is_some_and(|value| value == "none")
        {
            if argument == "--network" {
                arguments.next();
            }
        } else if argument.starts_with("--network") {
            return Err("only --network=none is supported by the headless runner".to_string());
        } else {
            return Err(format!("unknown runtime option: {argument}\n{USAGE}"));
        }
    }

    if shell && environment.iter().any(|(name, _)| name == "User") {
        return Err("shell mode does not allow overriding the authenticated User".to_string());
    }
    let executable = if shell {
        SHELL_EXECUTABLE.to_string()
    } else {
        app.ok_or_else(|| format!("missing Xila executable after --\n{USAGE}"))?
    };
    if !is_valid_vfs_path(&executable) || executable.ends_with('/') {
        return Err(
            "the executable must be an absolute Xila VFS path without a separator at its end"
                .to_string(),
        );
    }
    Ok(Config {
        disk,
        seed,
        mounts,
        environment,
        shell,
        executable,
        arguments: app_arguments,
    })
}

fn is_valid_vfs_path(path: &str) -> bool {
    path.starts_with('/')
        && Path::from_str(path).is_valid()
        && !path
            .split('/')
            .any(|component| matches!(component, "." | ".."))
}

fn parse_environment(value: &str) -> Result<(String, String), String> {
    let (name, value) = value
        .split_once('=')
        .ok_or("environment must use KEY=VALUE")?;
    if name.is_empty() || name.contains('=') || name.contains('\0') || value.contains('\0') {
        return Err("environment variable name/value is invalid".to_string());
    }
    Ok((name.to_string(), value.to_string()))
}

#[xila::task::run(
    executor = drivers_std::executor::instantiate_static_executor!(),
    manager = &TASK_MANAGER
)]
async fn main(task_manager: &'static xila::task::Manager) {
    drivers_std::memory::instantiate_global_allocator!();
    if let Err(error) = install_signal_handlers() {
        eprintln!("xila-runtime: {error}");
        process::exit(70);
    }
    let arguments: Vec<String> = env::args().skip(1).collect();
    if arguments.len() == 1 && matches!(arguments[0].as_str(), "--help" | "-h") {
        println!("{USAGE}");
        process::exit(0);
    }
    if arguments.len() == 1 && matches!(arguments[0].as_str(), "--version" | "-V") {
        println!("xila-runtime {}", env!("CARGO_PKG_VERSION"));
        process::exit(0);
    }
    let config = match parse_args(arguments.iter()) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("{error}");
            process::exit(2);
        }
    };
    match run_runtime(task_manager, config).await {
        Ok(code) => process::exit(code),
        Err(error) => {
            eprintln!("xila-runtime: {error}");
            process::exit(70);
        }
    }
}

/// What this runner has. It has no session: it runs one program itself, so it has no power
/// device for a shutdown.
fn product(config: Config, root: impl FnOnce() -> xila::little_fs::FileSystem + 'static) -> System {
    let Config {
        mounts,
        environment,
        shell,
        ..
    } = config;
    let system = System::new("xila-runtime", host::base(root))
        .on_failure(|part, error| fail(&format!("cannot start {part}: {error}")))
        .devices([
            #[cfg(feature = "log-ring")]
            Device::log(),
        ])
        .programs([
            Program::device(WASM_EXECUTABLE, host::wasm_runtime()),
            Program::new(SHELL_EXECUTABLE, command_line_shell::ShellExecutable),
            Program::new(
                "/applications/executables/package",
                package::PackageExecutable,
            ),
        ])
        .executable_formats(native_executables::FORMATS)
        .steps([
            // Host mount paths are explicit capabilities.
            Step::new(Stage::Devices, "host directories", async |start| {
                for mount in mounts {
                    if let Err(error) = mount_host_directory(start, &mount).await {
                        fail(&error);
                    }
                }
            }),
            // The process environment is never copied.
            Step::new(Stage::Programs, "environment", async move |start| {
                for (name, value) in environment {
                    let set = start
                        .task_manager
                        .set_environment_variable(start.task, &name, &value);
                    if let Err(error) = set {
                        fail(&format!(
                            "cannot set environment variable {name}: {error:?}"
                        ));
                    }
                }
            }),
        ]);
    // Without a login, only root exists.
    if shell { system.accounts() } else { system }
}

async fn run_runtime(
    task_manager: &'static xila::task::Manager,
    mut config: Config,
) -> Result<i32, String> {
    #[cfg(feature = "log-ring")]
    host::install_log_ring();
    xila::log::initialize(&drivers_std::log::Logger)
        .map_err(|error| format!("logging initialization failed: {error:?}"))?;
    prepare_disk(&config)?;
    let drive =
        host::open_disk(&config.disk).map_err(|error| format!("cannot open disk: {error}"))?;
    let root = host::mount_disk(&config.disk, drive)?;

    let path = config.executable.clone();
    let mut arguments = core::mem::take(&mut config.arguments);
    // A failure of the start has the exit status of the other errors of this program.
    std::panic::set_hook(Box::new(|information| fail(information)));
    let running = product(config, || root).start(task_manager).await;
    let _ = std::panic::take_hook();

    // This runner has no session: it runs one program and gives its exit status.
    let (vfs, task) = (running.start.virtual_file_system, running.start.task);
    let standard = Standard::open(
        &"/devices/standard_io/input",
        &"/devices/standard_io/output",
        &"/devices/standard_io/error",
        task,
        vfs,
        running.context,
    )
    .await
    .map_err(|error| format!("cannot open host standard streams: {error:?}"))?;
    if path == WASM_EXECUTABLE {
        separate_guest_arguments(&mut arguments);
    }
    wasm::clear_shutdown_request();
    let executable = executable::execute(
        running.context,
        Path::from_str(&path),
        arguments,
        standard,
        None,
    )
    .await
    .map_err(|error| format!("cannot execute {path}: {error:?}"))?;
    let result = executable.join().await;
    let signal = SHUTDOWN_SIGNAL.load(Ordering::Relaxed);
    // Commit and unmount the storage before the process exits. This runner does
    // not call `VirtualFileSystem::uninitialize`: that requires that no file is
    // open, and a program that still runs in the background can hold one.
    // `shutdown_storage` checks this itself and frees nothing.
    if let Err(error) = vfs.shutdown_storage().await {
        eprintln!("xila-runtime: cannot unmount the storage: {error:?}");
    }
    Ok(if signal != 0 {
        128 + signal
    } else {
        system::exit_status(result).into()
    })
}

/// Ends the process because the start failed.
fn fail(error: &dyn std::fmt::Display) -> ! {
    eprintln!("xila-runtime: {error}");
    process::exit(70)
}

/// Makes the disk from the seed image if it does not exist.
fn prepare_disk(config: &Config) -> Result<(), String> {
    let size = if config.disk.exists() {
        std::fs::metadata(&config.disk)
            .map_err(|error| format!("cannot inspect disk {}: {error}", config.disk.display()))?
            .len()
    } else {
        std::fs::metadata(&config.seed)
            .map_err(|error| {
                format!(
                    "cannot inspect seed {}: {error}; create it with `mise run image:native` or pass an existing image with --seed",
                    config.seed.display()
                )
            })?
            .len()
    };
    if let Some(parent) = config
        .disk
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!("cannot create disk directory {}: {error}", parent.display())
        })?;
    }
    storage::prepare_disk(&config.disk, &config.seed, size)
        .map(drop)
        .map_err(|error| format!("disk initialization failed: {error}"))
}

async fn mount_host_directory(start: Start, mount: &MountSpec) -> Result<(), String> {
    use drivers_native::host_file_system::{HostFileSystem, HostFileSystemOptions};

    let (vfs, task) = (start.virtual_file_system, start.task);
    ensure_vfs_directory(vfs, task, &mount.xila).await?;
    let options = HostFileSystemOptions {
        read_only: mount.read_only,
        user: users::UserIdentifier::new(mount.uid),
        group: users::GroupIdentifier::new(mount.gid),
        file_permissions: Permissions::from_octal(mount.file_mode)
            .ok_or_else(|| "invalid file permissions".to_string())?,
        directory_permissions: Permissions::from_octal(mount.directory_mode)
            .ok_or_else(|| "invalid directory permissions".to_string())?,
    };
    let filesystem = HostFileSystem::open(&mount.host, options)
        .map_err(|error| format!("cannot open host mount {}: {error:?}", mount.host.display()))?;
    // A mount point has no separator at its end.
    let xila_path = PathOwned::from(mount.xila.as_str()).canonicalize();
    vfs.mount_file_system(filesystem, &xila_path, task)
        .await
        .map_err(|error| {
            format!(
                "cannot mount {} at {}: {error:?}",
                mount.host.display(),
                mount.xila
            )
        })
}

async fn ensure_vfs_directory(
    vfs: &'static xila::virtual_file_system::VirtualFileSystem,
    task: xila::task::TaskIdentifier,
    path: &str,
) -> Result<(), String> {
    let mut current = String::new();
    let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
    for part in parent.split('/').filter(|part| !part.is_empty()) {
        current.push('/');
        current.push_str(part);
        match vfs.create_directory(task, &current).await {
            Ok(()) | Err(xila::io_error::Kind::AlreadyExists) => {}
            Err(error) => return Err(format!("cannot create mount point {current}: {error:?}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An absolute path of this system.
    const HOST: &str = if cfg!(windows) { "C:/mnt" } else { "/mnt" };

    #[test]
    fn parses_repeated_mounts_environment_and_app_arguments() {
        let config = parse_args([
            "run",
            "--disk",
            "state.img",
            "--seed=base.img",
            "--mount",
            &format!("host={HOST},xila=/input,ro,uid=12,gid=13,file_mode=0444,directory_mode=0555"),
            &format!("--mount=host={HOST},xila=/output,rw"),
            "--env",
            "MODE=production",
            "--network=none",
            "--",
            "/applications/executables/wasm",
            "/input/main.wasm",
            "a",
            "b",
        ])
        .unwrap();
        assert_eq!(config.disk, PathBuf::from("state.img"));
        assert_eq!(config.mounts.len(), 2);
        assert!(config.mounts[0].read_only);
        assert_eq!(config.mounts[0].uid, 12);
        assert_eq!(config.mounts[0].file_mode, 0o444);
        assert!(!config.mounts[1].read_only);
        assert_eq!(
            config.environment,
            vec![(String::from("MODE"), String::from("production"))]
        );
        assert!(!config.shell);
        assert_eq!(config.executable, "/applications/executables/wasm");
        assert_eq!(
            config.arguments,
            vec![
                String::from("/input/main.wasm"),
                String::from("a"),
                String::from("b")
            ]
        );
    }

    #[test]
    fn has_only_the_devices_of_one_program() {
        let config = parse_args(["shell"]).unwrap();
        let plan = product(config, || unreachable!()).plan();
        let expected = [
            "/applications/executables/command_line_shell",
            "/applications/executables/package",
            "/applications/executables/wasm",
            #[cfg(feature = "log-ring")]
            "/devices/log",
        ];
        assert_eq!(plan.declared_paths(), expected);
    }

    #[test]
    fn separates_wasm_host_options_from_guest_arguments() {
        let separated = |arguments: &[&str]| {
            let mut arguments: Vec<String> =
                arguments.iter().map(|value| value.to_string()).collect();
            separate_guest_arguments(&mut arguments);
            arguments
        };
        assert_eq!(separated(&["/app.wasm"]), ["/app.wasm"]);
        assert_eq!(separated(&["/app.wasm", "a"]), ["/app.wasm", "--", "a"]);
        assert_eq!(
            separated(&["--developer-mode", "/app.wasm", "a", "b"]),
            ["--developer-mode", "/app.wasm", "--", "a", "b"]
        );
        assert_eq!(
            separated(&[
                "--instruction-limit",
                "42",
                "--developer-mode",
                "/app.wasm",
                "a"
            ]),
            [
                "--instruction-limit",
                "42",
                "--developer-mode",
                "/app.wasm",
                "--",
                "a"
            ]
        );
        assert_eq!(
            separated(&["--developer-mode", "/app.wasm", "--", "a"]),
            ["--developer-mode", "/app.wasm", "--", "a"]
        );
    }

    #[test]
    fn parses_interactive_shell_with_shared_runtime_options() {
        let config = parse_args([
            "shell",
            "--disk",
            "shell.img",
            "--network=none",
            "--mount",
            &format!("host={HOST},xila=/apps,ro"),
            "--env",
            "MODE=development",
        ])
        .unwrap();
        assert!(config.shell);
        assert_eq!(config.disk, PathBuf::from("shell.img"));
        assert_eq!(config.executable, SHELL_EXECUTABLE);
        assert!(config.arguments.is_empty());
        assert_eq!(config.mounts.len(), 1);
        assert!(config.mounts[0].read_only);
        assert_eq!(
            config.environment,
            vec![("MODE".into(), "development".into())]
        );
    }

    #[test]
    fn shell_rejects_extra_arguments_and_user_impersonation() {
        assert!(parse_args(["shell", "--", "/applications/executables/wasm"]).is_err());
        assert!(parse_args(["shell", "--env", "User=administrator"]).is_err());
        assert!(parse_args(["shell", "--network=host"]).is_err());
    }

    #[test]
    fn refuses_ambient_executable_paths_and_unsupported_networking() {
        assert!(
            parse_args(["run", "--", "relative.wasm"])
                .unwrap_err()
                .contains("absolute")
        );
        assert!(
            parse_args(["run", "--", "/../host/binary"])
                .unwrap_err()
                .contains("absolute")
        );
        assert!(
            parse_args(["run", "--", "/applications/executables/wasm/"])
                .unwrap_err()
                .contains("without a separator at its end")
        );
        assert!(
            parse_args([
                "run",
                "--network=tuntap",
                "--",
                "/applications/executables/wasm"
            ])
            .unwrap_err()
            .contains("only --network=none")
        );
        assert!(
            parse_args([
                "run",
                "--mount",
                "host=/tmp,xila=/x,ro,rw",
                "--",
                "/applications/executables/wasm"
            ])
            .is_err()
        );
    }

    #[test]
    fn rejects_invalid_mount_metadata_and_environment() {
        assert!(
            parse_args([
                "run",
                "--mount",
                "host=/tmp,xila=/x,uid=65536",
                "--",
                "/applications/executables/wasm"
            ])
            .is_err()
        );
        assert!(
            parse_args([
                "run",
                "--mount",
                "host=/tmp,xila=/x,file_mode=0999",
                "--",
                "/applications/executables/wasm"
            ])
            .is_err()
        );
        assert!(
            parse_args([
                "run",
                "--env",
                "NO_EQUALS",
                "--",
                "/applications/executables/wasm"
            ])
            .is_err()
        );
    }
}
