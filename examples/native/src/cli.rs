use getargs_derive::GetArgs;
use std::string::{String, ToString};
use xila::{graphics::screenshot::SCREEN_SNAPSHOT_MAX_PIXELS, log};

pub const MINIMUM_DISK_SIZE: u64 = (xila::file_system::mbr::Mbr::MINIMUM_START_BLOCK + 2)
    * xila::file_system::mbr::Mbr::SIZE as u64;

// The parser displays range expressions literally; keep its numeric bound and help in sync.
const _: () = assert!(MINIMUM_DISK_SIZE == 1049600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterfaceMode {
    Graphical,
    Terminal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DisplayDriver {
    #[default]
    Native,
    Headless,
}

pub struct Config {
    pub interface: InterfaceMode,
    pub networking: bool,
    pub mock_wifi: bool,
    pub display_driver: DisplayDriver,
    pub debug_transport: bool,
    pub resolution: (i16, i16),
    pub disk_path: String,
    #[cfg(feature = "crash")]
    pub crash_file: Option<String>,
    pub seed_image: String,
    pub disk_size: u64,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub interface_name: String,
    #[cfg(target_os = "linux")]
    pub uart_ports: Vec<(String, String)>,
}

#[derive(GetArgs)]
#[command(
    name = "native_example",
    about = "Run the Xila native example.",
    version
)]
struct Arguments<'a> {
    /// Use the graphical interface (default).
    #[arg(short = 'g', long = "gui", conflicts_with = "terminal")]
    gui: bool,
    /// Use the terminal interface.
    #[arg(short = 't', long = "terminal")]
    terminal: bool,
    /// Select the graphical output driver.
    #[arg(long = "display-driver", conflicts_with = "terminal", value_parser = parse_display_driver)]
    display_driver: Option<DisplayDriver>,
    /// Start the Debug application in the background (always on with the headless driver).
    #[arg(long = "debug-transport", conflicts_with = "terminal")]
    debug_transport: bool,
    /// Enable networking (default).
    #[arg(short = 'n', long = "network", conflicts_with = "no_network")]
    network: bool,
    /// Disable networking.
    #[arg(short = 'N', long = "no-network")]
    no_network: bool,
    /// Mount a deterministic Wi-Fi mock (no host adapter access).
    #[arg(long = "mock-wifi")]
    mock_wifi: bool,
    /// Display resolution; each dimension must be between 1 and 32767.
    #[arg(short = 'r', long = "resolution", default_value = "800x600", value_name = "WIDTHxHEIGHT", value_parser = parse_resolution)]
    resolution: (i16, i16),
    /// Backing disk image.
    #[arg(
        short = 'p',
        long = "disk-path",
        default_value = "./drive.img",
        value_name = "PATH",
        allow_hyphen_values = true
    )]
    disk_path: &'a str,
    /// Pending crash file (default: append .crash.pending to the disk path).
    #[cfg(feature = "crash")]
    #[arg(long, value_name = "PATH", value_parser = non_empty)]
    crash_file: Option<&'a str>,
    /// Reference image imported only when the backing disk is absent.
    #[arg(
        long = "seed-image",
        default_value = "./seed.img",
        value_name = "PATH",
        allow_hyphen_values = true
    )]
    seed_image: &'a str,
    /// Capacity in bytes (minimum: 1049600 for the MBR and filesystem).
    #[arg(short = 's', long = "disk-size", default_value_t = 16 * 1024 * 1024, value_name = "BYTES", value_parser = 1049600..)]
    disk_size: u64,
    /// Host TUN/TAP interface.
    #[arg(short = 'i', long = "interface-name", default_value = "xila0", value_name = "NAME", value_parser = non_empty, allow_hyphen_values = true)]
    interface_name: &'a str,
    /// Mount a host serial port at /devices/uart/<NAME> (Linux only).
    #[cfg(target_os = "linux")]
    #[arg(long = "uart", value_name = "NAME=PATH", value_parser = parse_uart_port)]
    uart: getargs_derive::Values<(&'a str, &'a str), 16>,
}

fn parse_resolution(value: &str) -> Result<(i16, i16), ()> {
    let (width, height) = value.split_once('x').ok_or(())?;
    let width = width.parse::<i16>().map_err(|_| ())?;
    let height = height.parse::<i16>().map_err(|_| ())?;
    if width <= 0 || height <= 0 {
        return Err(());
    }
    Ok((width, height))
}

fn parse_display_driver(value: &str) -> Result<DisplayDriver, ()> {
    match value {
        "native" => Ok(DisplayDriver::Native),
        "headless" => Ok(DisplayDriver::Headless),
        _ => Err(()),
    }
}

fn non_empty(value: &str) -> Result<&str, ()> {
    if value.is_empty() { Err(()) } else { Ok(value) }
}

#[cfg(target_os = "linux")]
fn parse_uart_port(value: &str) -> Result<(&str, &str), ()> {
    let (name, path) = value.split_once('=').ok_or(())?;
    let invalid_name = name.is_empty() || matches!(name, "." | "..") || name.contains(['/', '\0']);
    if invalid_name || path.is_empty() || path.contains('\0') {
        return Err(());
    }
    Ok((name, path))
}

pub fn parse<'a, I>(arguments: I) -> Result<Config, getargs_derive::Error<'a>>
where
    I: IntoIterator<Item = &'a str>,
{
    let arguments = Arguments::from_args(arguments.into_iter())?;

    Ok(Config {
        interface: if arguments.gui || !arguments.terminal {
            InterfaceMode::Graphical
        } else {
            InterfaceMode::Terminal
        },
        networking: arguments.network || !arguments.no_network,
        mock_wifi: arguments.mock_wifi,
        display_driver: arguments.display_driver.unwrap_or_default(),
        debug_transport: arguments.debug_transport
            || arguments.display_driver == Some(DisplayDriver::Headless),
        resolution: arguments.resolution,
        disk_path: arguments.disk_path.to_string(),
        #[cfg(feature = "crash")]
        crash_file: arguments.crash_file.map(str::to_string),
        seed_image: arguments.seed_image.to_string(),
        disk_size: arguments.disk_size,
        interface_name: arguments.interface_name.to_string(),
        #[cfg(target_os = "linux")]
        uart_ports: arguments
            .uart
            .iter()
            .map(|(n, p)| ((*n).to_string(), (*p).to_string()))
            .collect(),
    })
}

/// Reads the command line and prepares the process: the signals, the terminal, the
/// crash reports and the log. Ends the process if an option is not correct.
pub fn initialize(_task_manager: &'static xila::task::Manager) -> Config {
    #[cfg(all(feature = "profiling", target_os = "linux"))]
    drivers_std::profiling::start_from_environment().expect("Failed to start profiling snapshots");
    #[cfg(feature = "terminal-interrupt")]
    drivers_std::console::INTERRUPT.initialize(_task_manager);
    drivers_std::console::install_terminal_restore_hook();
    crate::power::install_signal_handlers();
    drivers_std::console::enable_escape_sequences();

    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let config = match parse(arguments.iter().map(String::as_str)) {
        Ok(config) => config,
        Err(error) if error.is_help() || error.is_version() => {
            println!("{error}");
            // Returning from the task does not stop the native executor.
            std::process::exit(0);
        }
        Err(error) => refuse(&format!(
            "Invalid command-line arguments: {error}\nTry --help for usage."
        )),
    };
    let area = usize::from(config.resolution.0.unsigned_abs())
        * usize::from(config.resolution.1.unsigned_abs());
    if config.interface == InterfaceMode::Graphical
        && config.display_driver == DisplayDriver::Headless
        && area > SCREEN_SNAPSHOT_MAX_PIXELS
    {
        refuse(&format!(
            "Invalid headless display resolution: area exceeds the {SCREEN_SNAPSHOT_MAX_PIXELS} pixel limit."
        ));
    }
    #[cfg(feature = "crash")]
    config.install_crash_reports();

    #[cfg(feature = "log-ring")]
    crate::host::install_log_ring();
    log::initialize(&drivers_std::log::Logger).unwrap();
    // The network needs a TAP interface, which only Linux has (platforms#34).
    if config.networking && !cfg!(target_os = "linux") {
        log::information!(
            "The network is available only on Linux for now. Xila starts without a network."
        );
    }
    config
}

fn refuse(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(2);
}

/// Shows only warnings from now on if a person can type on the terminal. The ring
/// keeps the messages, and other programs that read the output get them.
pub fn quiet_console() {
    if cfg!(feature = "log-ring") && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        log::set_console_level(log::LevelFilter::Warning);
    }
}

#[cfg(feature = "crash")]
impl Config {
    /// The file that keeps a crash report until the next start.
    pub fn pending_crash(&self) -> std::path::PathBuf {
        drivers_std::crash::pending_path(
            std::path::Path::new(&self.disk_path),
            self.crash_file.as_deref().map(std::path::Path::new),
        )
    }

    fn install_crash_reports(&self) {
        let pending = self.pending_crash();
        for path in [&self.disk_path, &self.seed_image] {
            let path = std::path::Path::new(path);
            let same = match (pending.canonicalize(), path.canonicalize()) {
                (Ok(pending), Ok(path)) => pending == path,
                _ => std::path::absolute(&pending).ok() == std::path::absolute(path).ok(),
            };
            if same {
                refuse("The crash file must differ from the disk and seed image paths.");
            }
        }
        match drivers_std::crash::install(&pending) {
            // The reports stay on until the end of the process.
            Ok(registration) => core::mem::forget(registration),
            Err(error) => eprintln!("Failed to install crash reporting: {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DisplayDriver, InterfaceMode, MINIMUM_DISK_SIZE, parse};

    #[test]
    fn mock_wifi_can_run_without_host_networking() {
        let config = parse(["--no-network", "--mock-wifi"]).unwrap();
        assert!(config.mock_wifi);
        assert!(!config.networking);
    }

    #[test]
    fn defaults_preserve_the_current_example_setup() {
        let config = parse([] as [&str; 0]).unwrap();

        assert_eq!(config.interface, InterfaceMode::Graphical);
        assert!(config.networking);
        assert!(!config.mock_wifi);
        assert_eq!(config.display_driver, DisplayDriver::Native);
        assert_eq!(config.resolution, (800, 600));
        assert_eq!(config.disk_path, "./drive.img");
        assert_eq!(config.disk_size, 16 * 1024 * 1024);
        assert_eq!(config.interface_name, "xila0");
    }

    #[test]
    fn parses_runtime_options() {
        let config = parse([
            "--terminal",
            "--no-network",
            "--resolution",
            "1024x768",
            "--disk-path",
            "/tmp/xila.img",
            "--disk-size",
            "33554432",
            "--interface-name",
            "xila1",
        ])
        .unwrap();

        assert_eq!(config.interface, InterfaceMode::Terminal);
        assert!(!config.networking);
        assert_eq!(config.resolution, (1024, 768));
        assert_eq!(config.disk_path, "/tmp/xila.img");
        assert_eq!(config.disk_size, 33_554_432);
        assert_eq!(config.interface_name, "xila1");
    }

    #[test]
    fn parses_headless_display_driver() {
        let config = parse(["--display-driver", "headless"]).unwrap();
        assert_eq!(config.display_driver, DisplayDriver::Headless);
        assert!(config.debug_transport);
        assert!(!parse([] as [&str; 0]).unwrap().debug_transport);
        assert_eq!(
            parse(["--display-driver", "native"])
                .unwrap()
                .display_driver,
            DisplayDriver::Native
        );
        assert!(parse(["--display-driver", "dummy"]).is_err());
    }

    #[test]
    fn preserves_hyphen_prefixed_string_option_values() {
        let config = parse(["--disk-path", "-drive.img", "--interface-name", "-xila0"]).unwrap();
        assert_eq!(config.disk_path, "-drive.img");
        assert_eq!(config.interface_name, "-xila0");
    }

    #[test]
    fn rejects_conflicting_modes() {
        assert!(parse(["--terminal", "--gui"]).is_err());
        assert!(parse(["--network", "--no-network"]).is_err());
        assert!(parse(["--gui", "--terminal"]).is_err());
        assert!(parse(["--terminal", "--display-driver", "headless"]).is_err());
        assert!(parse(["--no-network", "--network"]).is_err());
    }

    #[test]
    fn rejects_invalid_values() {
        assert!(parse(["--resolution", "0x600"]).is_err());
        assert!(parse(["--resolution", "800"]).is_err());
        assert!(parse(["--resolution", "32768x600"]).is_err());
        let below_minimum = (MINIMUM_DISK_SIZE - 1).to_string();
        assert!(parse(["--disk-size", &below_minimum]).is_err());
        let minimum = MINIMUM_DISK_SIZE.to_string();
        assert!(parse(["--disk-size", &minimum]).is_ok());
        assert!(parse(["--interface-name", ""]).is_err());
        assert!(parse(["--unknown"]).is_err());
    }

    #[test]
    fn generated_help_and_version_are_information_requests() {
        for flag in ["--help", "-h", "--version", "-V"] {
            let error = parse([flag]).err().unwrap();
            assert!(error.is_help() || error.is_version());
            assert!(error.to_string().contains("native_example"));
        }
    }

    #[test]
    fn malformed_values_are_borrowed_parser_errors() {
        let value = String::from("not-a-resolution");
        let error = parse(["--resolution", value.as_str()]).err().unwrap();
        assert!(
            matches!(error, getargs_derive::Error::InvalidValue { value: actual, .. }
            if actual.as_ptr() == value.as_ptr())
        );
    }

    #[test]
    fn parser_relations_and_ranges_report_the_offending_options() {
        let error = parse(["--gui", "--terminal"]).err().unwrap();
        assert!(matches!(
            error,
            getargs_derive::Error::ArgumentConflict { .. }
        ));
        let error = parse(["--disk-size", "1"]).err().unwrap();
        assert!(matches!(
            error,
            getargs_derive::Error::ValueOutOfRange { value: "1", .. }
        ));
    }

    #[test]
    fn disk_size_error_reports_the_numeric_minimum() {
        let value = String::from("1");
        let error = parse(["--disk-size", value.as_str()]).err().unwrap();
        assert_eq!(
            error.to_string(),
            "invalid value '1' for '--disk-size <BYTES>': 1 is not in 1049600.."
        );
        assert!(
            matches!(error, getargs_derive::Error::ValueOutOfRange { value: actual, .. }
            if actual.as_ptr() == value.as_ptr())
        );
    }

    #[test]
    fn suggests_misspelled_resolution_option() {
        let error = parse(["--resoluton", "800x600"]).err().unwrap();
        assert!(
            error
                .to_string()
                .contains("similar argument exists: '--resolution'")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parses_uart_port_mappings() {
        let cfg = parse(["--uart", "rs485=/dev/ttyS0", "--uart", "modbus=/dev/ttyS1"]).unwrap();
        assert_eq!(cfg.uart_ports[0], ("rs485".into(), "/dev/ttyS0".into()));
        assert_eq!(cfg.uart_ports[1], ("modbus".into(), "/dev/ttyS1".into()));
        for bad in ["", "x", "=/dev/x", "x=", "a/b=/dev/x", "..=/dev/x"] {
            assert!(parse(["--uart", bad]).is_err(), "accepted {bad:?}");
        }
    }
}
