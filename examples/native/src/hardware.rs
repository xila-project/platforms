//! The drivers of the desktop product: the disk image, the window, the sound output,
//! the serial ports and the network interface of the computer.

use std::{path::Path, process::exit};

use system::{Base, Device, Network, Start};
use xila::{
    graphics::{self, input::InputKind},
    log, network,
};

use crate::{
    cli::{Config, DisplayDriver},
    host, power, storage,
};

pub fn base(config: &Config) -> Base {
    let (disk, seed) = (config.disk_path.clone(), config.seed_image.clone());
    let size = config.disk_size;
    host::base(move || {
        let disk = Path::new(&disk);
        storage::prepare_disk(disk, Path::new(&seed), size)
            .expect("Failed to import reference disk; existing disks are never replaced");
        let drive = host::open_disk(disk).expect("Failed to open disk");
        #[cfg(feature = "crash")]
        let _ = DRIVE.set(drive);
        // Not a panic: a panic saves a crash report for a later start.
        host::mount_disk(disk, drive).unwrap_or_else(|message| {
            eprintln!("{message}");
            exit(1);
        })
    })
}

/// The disk, whose size the crash reports need.
#[cfg(feature = "crash")]
static DRIVE: std::sync::OnceLock<&drivers_std::drive_file::FileDrive> = std::sync::OnceLock::new();

/// Moves the crash report of the previous start to the root file system.
#[cfg(feature = "crash")]
pub async fn import_crash(start: Start, pending: std::path::PathBuf, disk_size: u64) {
    use xila::file_system::mbr::{Mbr, PartitionKind};

    let capacity = DRIVE
        .get()
        .and_then(|drive| Mbr::read_from_device(*drive).ok())
        .and_then(|table| {
            table
                .partitions
                .into_iter()
                .find(|entry| entry.is_valid() && entry.kind == PartitionKind::Xila)
        })
        .map_or(disk_size, |entry| {
            u64::from(entry.block_count) * Mbr::SIZE as u64
        });
    let files = start.virtual_file_system;
    if let Err(error) = drivers_std::crash::import_pending(files, &pending, capacity).await {
        log::warning!("Failed to import the pending crash report: {error}");
    }
}

/// The window, or the screen in memory, with its inputs.
pub async fn graphics(
    start: Start,
    driver: DisplayDriver,
    (width, height): (i16, i16),
) -> Option<&'static graphics::Manager> {
    let resolution = device::screen::Point::new(width, height);
    let buffer_size = graphics::get_minimal_buffer_size(&resolution);
    let time = start.time_manager;
    let manager = match driver {
        DisplayDriver::Native => {
            let (screen, pointer, keyboard, mut events) =
                drivers_native::window_screen::new(resolution)
                    .await
                    .unwrap();
            start
                .task_manager
                .spawn(start.task, "Event Loop", None, async move |_| {
                    events.run(power::request_power_off).await;
                })
                .await
                .unwrap();
            let (pointer, keyboard) = (Box::leak(Box::new(pointer)), Box::leak(Box::new(keyboard)));
            graphics::initialize_with_input_devices(
                time,
                Box::leak(Box::new(screen)),
                &[
                    (&*pointer, InputKind::Pointer),
                    (&*keyboard, InputKind::Keypad),
                ],
                buffer_size,
                true,
            )
            .await
        }
        DisplayDriver::Headless => {
            let screen =
                drivers_headless::HeadlessScreenDevice::new(resolution).unwrap_or_else(|error| {
                    eprintln!("Failed to create headless display: {error}");
                    exit(2);
                });
            let screen = Box::leak(Box::new(screen));
            graphics::initialize_with_input_devices(time, screen, &[], buffer_size, true).await
        }
    };
    Some(system::graphics::run(start, manager).await)
}

/// The network clients are always there. Programs get the network only with an
/// interface: `tunnel0` on the host, or the Wi-Fi of a test.
pub async fn network(start: Start, interface: Option<String>, mock_wifi: bool) -> Option<Network> {
    let manager: &'static network::Manager = Box::leak(Box::new(network::initialize(
        start.task_manager,
        start.virtual_file_system,
        start.time_manager,
        &drivers_shared::devices::RandomDevice,
    )));
    let has_interface = interface.is_some() || mock_wifi;
    #[cfg(target_os = "linux")]
    if let Some(name) = interface {
        mount_tunnel(start, manager, &name).await;
    }
    if mock_wifi {
        let (controller, runner) = drivers_native::wifi::MockWifiController::new(
            drivers_native::wifi::MockWifiConfiguration::demo(),
        )
        .expect("Invalid mock Wi-Fi fixture");
        let (packets, _) = network::create_loopback_device();
        manager
            .mount_interface(start.task, "wlan0", packets, controller, None)
            .await
            .expect("Failed to mount mock Wi-Fi");
        start
            .task_manager
            .spawn(start.task, "Mock Wi-Fi", None, async move |_| {
                runner.run().await
            })
            .await
            .expect("Failed to spawn mock Wi-Fi runner");
    }
    Some(Network {
        manager,
        has_interface,
    })
}

#[cfg(target_os = "linux")]
async fn mount_tunnel(start: Start, manager: &'static network::Manager, name: &str) {
    use drivers_std::tuntap::{self, DEFAULT_DNS_SERVERS, IP_ADDRESSES, ROUTES};
    use xila::{file_system::AccessFlags, virtual_file_system::File};

    let (interface, controller) =
        tuntap::new(name, false, true).expect("Failed to create network interface.");
    manager
        .mount_interface(start.task, "tunnel0", interface, controller, None)
        .await
        .expect("Failed to mount network interface.");
    let mut file = File::open(
        start.virtual_file_system,
        start.task,
        "/devices/network/tunnel0",
        AccessFlags::READ_WRITE.into(),
    )
    .await
    .expect("Failed to open network interface file.");
    for address in IP_ADDRESSES {
        let address = network::IpCidrAbi::from(*address);
        file.control(network::ADD_IP_ADDRESS, &address).await.ok();
    }
    for route in ROUTES {
        let route = network::RouteAbi::from(*route);
        file.control(network::ADD_ROUTE, &route).await.ok();
    }
    for server in DEFAULT_DNS_SERVERS {
        let server = network::IpAddressAbi::from(*server);
        file.control(network::ADD_DNS_SERVER, &server).await.ok();
    }
    file.close(start.virtual_file_system).await.unwrap();
}

/// Lines that applications can use without a board.
#[cfg(feature = "virtual-gpio")]
pub async fn virtual_gpio(start: Start) {
    drivers_shared::devices::virtual_gpio::mount(start.virtual_file_system, start.task)
        .await
        .expect("Failed to mount the virtual GPIO lines");
}

/// The option `--uart` exists only on Linux.
#[cfg(not(target_os = "linux"))]
pub fn serial_ports(_: &Config) -> [Device; 0] {
    []
}

/// The serial ports of the option `--uart`.
#[cfg(target_os = "linux")]
pub fn serial_ports(config: &Config) -> Vec<Device> {
    use drivers_peripherals::uart::UartHandle;
    use drivers_std::uart::{Config, LinuxUart};

    let port = |(name, path): (String, String)| {
        let node = format!("/devices/uart/{name}").leak();
        Device::optional(node, move || {
            let port = LinuxUart::open(&path, Config::default())
                .map_err(|error| error.to_string())
                .and_then(|port| UartHandle::new(port).map_err(|error| error.to_string()))
                .unwrap_or_else(|error| {
                    eprintln!("Failed to open serial port '{name}' ({path}): {error}");
                    exit(2);
                });
            Ok(Box::leak(Box::new(port)))
        })
    };
    config.uart_ports.iter().cloned().map(port).collect()
}

#[cfg(feature = "audio")]
pub mod sound {
    //! The sound output of the computer.

    use std::cell::RefCell;

    use drivers_native::audio::{self, Runner, System};
    use xila::file_system::CharacterDevice;

    use super::log;

    thread_local! {
        static RUNNER: RefCell<Option<Runner>> = const { RefCell::new(None) };
    }

    pub fn open() -> Result<&'static dyn CharacterDevice, String> {
        // Keep the mixer pinned for the lifetime of every mounted VFS stream.
        let system: &'static System = Box::leak(Box::new(System::new().unwrap()));
        // SAFETY: the leaked service can never move or be freed.
        let system = unsafe { core::pin::Pin::new_unchecked(system) };
        let runner = audio::new(system, 1).map_err(|error| error.to_string())?;
        RUNNER.set(Some(runner));
        log::information!("Native audio ready");
        Ok(Box::leak(Box::new(::audio::AudioStreamDevice::new(system))))
    }

    /// Releases the output after a failure of the host.
    pub fn check() {
        RUNNER.with_borrow_mut(|runner| {
            if let Some(Err(error)) = runner.as_ref().map(Runner::check) {
                log::warning!("Native audio stopped: {error}; restart to reopen the host output");
                *runner = None;
            }
        });
    }
}

/// Lets applications act as a keyboard, media remote and mouse toward this computer.
/// The uinput request numbers use the generic layout of the Linux kernel, which only
/// these architectures have.
#[cfg(all(
    feature = "human-interface",
    target_os = "linux",
    any(
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "arm",
        target_arch = "aarch64",
        target_arch = "riscv32",
        target_arch = "riscv64"
    )
))]
pub fn human_interface() -> Result<&'static dyn xila::file_system::CharacterDevice, String> {
    use drivers_peripherals::{PeripheralDevice, human_interface::HumanInterfaceHandle};

    let controller = drivers_std::human_interface::UinputController::open()
        .map_err(|error| format!("{error}; write access to /dev/uinput is required"))?;
    log::information!("Human interface emulation ready");
    Ok(Box::leak(Box::new(PeripheralDevice::new(
        HumanInterfaceHandle::new(controller),
    ))))
}

#[cfg(all(
    feature = "human-interface",
    not(all(
        target_os = "linux",
        any(
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "riscv32",
            target_arch = "riscv64"
        )
    ))
))]
pub fn human_interface() -> Result<&'static dyn xila::file_system::CharacterDevice, String> {
    Err("this computer has no uinput driver".into())
}
