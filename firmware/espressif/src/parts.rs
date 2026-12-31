//! The parts of a declaration that each Espressif board can use.

use alloc::boxed::Box;
#[cfg(feature = "services")]
use alloc::format;
use core::time::Duration;

use drivers_espressif::{
    console, memory::PSRAM_REGION, power::BoardPower, random::RandomDevice, time::TimeDevice,
};
use drivers_peripherals::real_time_clock::RealTimeClockHandle;
use peripherals::real_time_clock::RealTimeClockController;
#[cfg(any(feature = "wifi", feature = "i2s"))]
use system::Start;
use system::{Base, Clock, Console, Device, Program, Service, Stage, Step, Storage};
#[cfg(feature = "wifi")]
use system::{Clients, Network};
#[cfg(feature = "services")]
use xila::executable::ExecutableContext;
use xila::{log, task, time, virtual_file_system::File};

use crate::{BUILD_EPOCH, MemoryReport, StoragePartition, build_date, flash};

/// How long the start waits for the boot report to reach the console before the
/// sessions: at most 50 checks, 2 seconds in all.
const BOOT_REPORT_DRAIN_ATTEMPTS: usize = 50;
const BOOT_REPORT_DRAIN_INTERVAL: Duration = Duration::from_millis(40);

/// The root file system in the flash of the chip, the clock and the console.
///
/// The clock starts from the build date. When `real_time_clock` holds a time that is
/// not earlier, that time replaces the build date, like `hctosys` in Linux.
pub fn base(
    flash: esp_hal::peripherals::FLASH<'static>,
    storage: StoragePartition,
    random: &'static RandomDevice,
    real_time_clock: &'static dyn RealTimeClockController,
) -> Base {
    let flash = esp_hal::flash::Flash::new(flash, esp_hal::flash::Config::default())
        .expect("Failed to identify the flash chip");
    let terminal_input = Box::leak(Box::new(console::standard_input()));
    #[cfg(feature = "terminal-interrupt")]
    terminal_input.enable_interrupts(&console::INTERRUPT, &crate::TASK_MANAGER);
    let terminal_output = Box::leak(Box::new(console::standard_output()));
    let partition = Box::leak(Box::new(flash::LittleFsPartition::new(flash, storage)));
    Base::new(
        Storage::Flash(partition),
        Clock::build_date(&TimeDevice, BUILD_EPOCH, move |manager| {
            read_real_time_clock(manager, real_time_clock)
        }),
        Console::new(terminal_input, terminal_output),
        random,
        // Not each board has a true random source, and the number is not secret.
        // The emulator of the ESP32-C6 has no random register, and the model of the ESP32-C3
        // repeats its sequence: their number can be the same at each start.
        esp_hal::rng::Rng::new().random(),
    )
}

fn read_real_time_clock(
    manager: &time::Manager<'static>,
    real_time_clock: &dyn RealTimeClockController,
) {
    match time::real_time_clock::synchronize_from_real_time_clock(
        manager,
        real_time_clock,
        build_date(),
    ) {
        Ok(true) => log::information!("Xila: UTC initialized from the real-time clock"),
        Ok(false) => {
            log::information!("Xila: the real-time clock holds no valid time; using the build date")
        }
        Err(error) => {
            log::warning!("Xila: real-time clock read failed ({error}); using the build date")
        }
    }
}

/// The devices of each board: the power, the real-time clock at
/// `/devices/time/real_time_clock`, and the ones of the features of this crate.
pub fn devices(
    real_time_clock: &'static dyn RealTimeClockController,
) -> impl IntoIterator<Item = Device> {
    [
        Device::power(BoardPower),
        Device::peripheral("real_time_clock", RealTimeClockHandle::new(real_time_clock)),
        #[cfg(feature = "log-ring")]
        Device::log(),
        #[cfg(feature = "watchdog")]
        Device::new(
            device::watchdog::WATCHDOG_PATH,
            Box::leak(Box::new(drivers_peripherals::PeripheralDevice::new(
                drivers_peripherals::watchdog::WatchdogHandle::new(),
            ))),
        ),
        // The state of the USB device that has the console.
        #[cfg(feature = "usb-device-status")]
        Device::peripheral(
            "usb0",
            drivers_peripherals::usb_device::UsbDeviceHandle::new(
                drivers_espressif::usb_device::bus_state(),
            ),
        ),
    ]
}

/// The analog input `/devices/adc/main`.
#[cfg(feature = "analog-input")]
pub fn analog_input(controller: drivers_espressif::peripherals::adc::EspAdc) -> Device {
    Device::peripheral("main", drivers_peripherals::adc::AdcHandle::new(controller))
}

/// The analog output `/devices/dac/main`.
#[cfg(feature = "dac")]
pub fn analog_output(controller: drivers_espressif::peripherals::dac::EspDac) -> Device {
    Device::peripheral("main", drivers_peripherals::dac::DacHandle::new(controller))
}

/// The CAN controller at 500 kbit/s, `/devices/can/can0`.
#[cfg(feature = "can")]
pub fn can(
    peripheral: esp_hal::peripherals::TWAI0<'static>,
    receive: impl esp_hal::gpio::interconnect::PeripheralInput<'static>,
    transmit: impl esp_hal::gpio::interconnect::PeripheralOutput<'static>,
    loopback: bool,
) -> Device {
    use drivers_espressif::peripherals::can::EspCan;
    use drivers_peripherals::can::CanHandle;
    use peripherals::can::{BusConfiguration, Mode};

    let configuration = BusConfiguration {
        nominal_bit_rate: 500_000,
        data_bit_rate: None,
        mode: if loopback {
            Mode::Loopback
        } else {
            Mode::Normal
        },
    };
    let controller =
        EspCan::new(peripheral, receive, transmit, configuration).expect("Failed to configure CAN");
    let configuration = controller.configuration();
    Device::peripheral(
        "can0",
        CanHandle::new(controller, configuration).expect("Failed to open the CAN controller"),
    )
}

/// Channel 0 of the PWM controller, `/devices/pwm/main`.
#[cfg(feature = "pwm")]
pub fn pwm(controller: drivers_espressif::peripherals::pwm::EspPwm) -> Device {
    let channel = peripherals::pwm::ChannelId::new(0);
    Device::peripheral(
        "main",
        drivers_peripherals::pwm::PwmHandle::new(Box::leak(Box::new(controller)), channel)
            .expect("Failed to open the PWM channel"),
    )
}

/// The 1-Wire bus, `/devices/one_wire/one_wire0`.
#[cfg(feature = "one_wire")]
pub fn one_wire(bus: drivers_espressif::peripherals::one_wire::RmtBus<'static>) -> Device {
    Device::peripheral(
        "one_wire0",
        drivers_peripherals::one_wire::OneWireHandle::new(bus),
    )
}

/// The keyboard, media remote and mouse of the USB device,
/// `/devices/human_interface/emulation`.
#[cfg(feature = "usb-human-interface")]
pub fn human_interface(
    controller: drivers_espressif::human_interface::UsbHumanInterfaceController,
) -> Device {
    Device::peripheral(
        "emulation",
        drivers_peripherals::human_interface::HumanInterfaceHandle::new(controller),
    )
}

/// The steps of each board, and the ones of the features of this crate.
pub fn steps(
    memory: MemoryReport,
    real_time_clock: &'static dyn RealTimeClockController,
) -> impl IntoIterator<Item = Step> {
    [
        // Stores UTC in the clock when it is known to be good, like `systohc` in Linux. The
        // task runs outside the clock manager, because an external chip blocks on its bus.
        Step::new(Stage::Devices, "real-time clock", async move |start| {
            start
                .spawn("Real-time clock write-back", async move |_| {
                    time::real_time_clock::write_back_to_real_time_clock(
                        start.time_manager,
                        real_time_clock,
                    )
                    .await;
                })
                .await
                .expect("Failed to spawn the real-time clock write-back task");
        }),
        // Logs the tasks that hold the executor for a long time.
        #[cfg(feature = "long-poll-log")]
        Step::new(Stage::Devices, "long poll log", async |start| {
            start
                .spawn("Long poll log", async move |_| {
                    drivers_shared::long_polls::log_long_polls(start.task_manager).await
                })
                .await
                .expect("Failed to spawn the long poll log task");
        }),
        // Allocations of 4 KiB or more prefer PSRAM, including the model buffers and the
        // tensor arena.
        #[cfg(feature = "neural-network")]
        Step::new(Stage::Devices, "neural network", |start| {
            drivers_shared::devices::neural_network::mount_processor_devices(
                start.virtual_file_system,
                start.task,
                MAXIMUM_MODEL_SIZE,
            )
        }),
        // The saved power policy.
        #[cfg(feature = "power-management")]
        Step::new(Stage::Graphics, "power policy", |start| {
            crate::power_configuration::apply(start.virtual_file_system, start.task)
        }),
        // The queue of messages that programs show to the user.
        #[cfg(all(feature = "graphical-shell", feature = "notifications"))]
        Step::new(Stage::Programs, "notifications", async |start| {
            let files = start.virtual_file_system;
            if let Err(error) = graphical_shell::mount_notifications(files, start.task).await {
                log::error!("Xila: cannot mount the notifications: {error}");
            }
        }),
        Step::new(Stage::Programs, "heap report", async move |_| {
            report_heap(&memory)
        }),
        Step::new(Stage::Services, "quiet console", |_| quiet_console()),
    ]
}

/// The largest neural network model of a board. stories260K takes 506,768 bytes
/// (applications#512).
#[cfg(feature = "neural-network")]
const MAXIMUM_MODEL_SIZE: usize = if cfg!(feature = "neural-network-language-model") {
    1024 * 1024
} else {
    256 * 1024
};

/// The pins `/devices/gpio/pin<number>`. The board withholds each pin that its own
/// drivers use.
#[cfg(feature = "gpio")]
pub fn pins(gpio: &'static drivers_espressif::shared::Gpio) -> Step {
    Step::new(Stage::Devices, "pins", async move |start| {
        let files = start.virtual_file_system;
        drivers_espressif::shared::mount_pin_devices(files, start.task, gpio)
            .await
            .expect("Failed to mount the GPIO devices");
    })
}

/// Starts the I2S controller of `node` and mounts it at `/devices/i2s/<name>`.
#[cfg(feature = "i2s")]
pub fn i2s(node: drivers_espressif::peripherals::i2s::Node) -> Step {
    Step::new(Stage::Devices, "I2S", |start| mount_i2s(start, node))
}

#[cfg(feature = "i2s")]
async fn mount_i2s(start: Start, node: drivers_espressif::peripherals::i2s::Node) {
    use drivers_espressif::peripherals::i2s::EspI2s;
    use drivers_peripherals::{DeviceClass, i2s::I2sHandle};

    let name = node.name;
    let mounted = match EspI2s::new(node, start.task_manager, start.task).await {
        Ok(controller) => {
            I2sHandle::new(controller)
                .mount(start.virtual_file_system, start.task, name)
                .await
        }
        Err(error) => Err(error),
    };
    match mounted {
        Ok(()) => log::information!("Xila: I2S mounted at /devices/i2s/{name}"),
        Err(error) => log::error!("Xila: I2S setup failed: {error:?}"),
    }
    #[cfg(feature = "i2s-board-test")]
    {
        use crate::i2s_board_test::{heartbeat, run};

        start
            .spawn("I2S board test heartbeat", |_| heartbeat())
            .await
            .expect("Failed to spawn the I2S board test heartbeat");
        start
            .spawn("I2S board test", async move |task| {
                run(start.virtual_file_system, task, name).await
            })
            .await
            .expect("Failed to spawn the I2S board test");
    }
}

/// Warns that the random device has no source of entropy. It must refuse each read, so that
/// the login that makes the first account fails.
pub fn no_entropy_source() -> Step {
    Step::new(Stage::Devices, "no entropy source", async |_| {
        log::warning!("First account creation is disabled because no entropy source is available");
    })
}

/// Checks that the random device gives values that change. A smoke test reads the
/// message.
pub fn check_random_device() -> Step {
    Step::new(Stage::Devices, "random device check", async |start| {
        let mut sample = [0u8; 8];
        File::read_slice_from_path(
            start.virtual_file_system,
            start.task,
            "/devices/random/source",
            &mut sample,
        )
        .await
        .expect("Failed to read from the random device");
        let (first, second) = sample.split_at(4);
        assert_ne!(first, second, "RNG returned a constant value");
        log::information!("Random generator works");
    })
}

/// Moves the retained crash report to the root file system.
#[cfg(feature = "crash")]
pub fn crash_report(report: Option<Box<[u8]>>, storage: StoragePartition) -> Step {
    Step::new(Stage::Accounts, "crash report", async move |start| {
        let Some(report) = report else {
            return;
        };
        let capacity = u64::from(storage.length);
        match xila::crash::persistence::import(start.virtual_file_system, &report, capacity).await {
            // The rename into the crash directory is durable (or the crash
            // loop limit dropped the report): release the retained slot.
            Ok(_) => crate::crash::release_retained(),
            Err(error) => log::warning!("Failed to import the retained crash report: {error}"),
        }
    })
}

/// The speaker `/devices/audio/playback`. `open` gives its transmitter on the executor
/// that runs the speaker task.
#[cfg(feature = "speaker")]
pub fn speaker(open: Box<dyn FnOnce() -> drivers_espressif::speaker::Transmitter>) -> Step {
    Step::new(Stage::Programs, "speaker", async move |start| {
        let (files, tasks) = (start.virtual_file_system, start.task_manager);
        match drivers_espressif::speaker::mount(open(), files, tasks, start.task).await {
            Ok(()) => log::information!("Xila: speaker mounted at /devices/audio/playback"),
            Err(error) => log::error!("Xila: speaker setup failed: {error:?}"),
        }
    })
}

/// Starts the radio. Without it, the board starts and has no network.
#[cfg(feature = "wifi")]
pub async fn wifi(
    start: Start,
    radio: drivers_espressif::wifi::Hardware,
    random: &'static RandomDevice,
) -> Option<Network> {
    drivers_espressif::wifi::initialize(
        radio,
        crate::heap(),
        start.task_manager,
        start.virtual_file_system,
        start.time_manager,
        random,
    )
    .await
    .inspect_err(|error| log::warning!("Wi-Fi: startup failed ({error})"))
    .ok()
    .map(|manager| Network {
        manager,
        has_interface: true,
    })
}

/// The network clients, with TLS if the build has a publisher key (see build.rs).
#[cfg(feature = "wifi")]
pub fn network_clients() -> Clients {
    #[cfg(xila_https_client)]
    return Clients::verified(
        env!("XILA_TLS_ANCHOR_PUBLIC_KEY"),
        BUILD_EPOCH as u64,
        core::num::NonZeroUsize::new(2).unwrap(),
    );
    #[cfg(not(xila_https_client))]
    Clients::plain()
}

/// Where a shell looks for a program.
pub const SEARCH_PATH: &str = "/system/executables:/applications/executables";

/// The handlers of raw ELF files, for developers.
#[cfg(feature = "native-dev")]
pub use crate::native::FORMATS as EXECUTABLE_FORMATS;
/// The feature `native-dev` is off.
#[cfg(not(feature = "native-dev"))]
pub static EXECUTABLE_FORMATS: &[xila::executable::ExecutableFormat] = &[];

/// The programs of the features of this crate, except the WebAssembly runtime, whose
/// limits the board gives ([`crate::WasmRunner::program`]). The paths are the ones of the
/// shortcuts of the seed image (`tools/fs_image/shortcuts`).
///
/// `sudo` starts programs of `/applications/executables` only, so the command-line
/// shell is there too, as the root shell. The terminal also starts its shell there.
///
/// The heap of a Python script is in the external RAM, if `memory` has one.
pub fn programs(memory: &MemoryReport) -> impl IntoIterator<Item = Program> {
    #[cfg(feature = "python")]
    let python_heap_size = if memory.external.is_some_and(|external| external.registered) {
        128 * 1024
    } else {
        32 * 1024
    };
    #[cfg(not(feature = "python"))]
    let _ = memory;
    [
        Program::new(crate::SHELL_PATH, command_line_shell::ShellExecutable),
        #[cfg(feature = "graphical-shell")]
        Program::new(
            crate::GRAPHICAL_SHELL_PATH,
            graphical_shell::ShellExecutable,
        ),
        Program::new(
            "/applications/executables/command_line_shell",
            command_line_shell::ShellExecutable,
        ),
        #[cfg(feature = "activity")]
        Program::new(
            "/applications/executables/activity",
            activity::ActivityExecutable,
        ),
        #[cfg(feature = "file-manager")]
        Program::new(
            "/applications/executables/file_manager",
            file_manager::FileManagerExecutable,
        ),
        #[cfg(feature = "settings")]
        Program::new(
            "/applications/executables/settings",
            settings::SettingsExecutable,
        ),
        #[cfg(feature = "terminal")]
        Program::new(
            "/applications/executables/terminal",
            terminal::TerminalExecutable,
        ),
        #[cfg(feature = "package-installer")]
        Program::new(
            "/applications/executables/package",
            package::PackageExecutable,
        ),
        #[cfg(feature = "console_management")]
        Program::new(
            "/applications/executables/transfer",
            transfer_application::TransferExecutable,
        ),
        #[cfg(feature = "secure-shell-server")]
        Program::new(
            "/applications/executables/secure_shell",
            secure_shell_server::SecureShellExecutable,
        ),
        #[cfg(feature = "storage-format")]
        Program::new(
            "/applications/executables/format",
            storage_format::FormatExecutable,
        ),
        // For root and the group `sudo`.
        #[cfg(feature = "python")]
        Program::mounted(
            "/applications/executables/python",
            move |context, task, path| {
                Box::pin(python::mount(context, task, path, python_heap_size))
            },
        ),
        // Each account can start the Python programs of installed packages.
        #[cfg(feature = "python")]
        Program::new(
            "/applications/executables/python_application",
            python_application::PythonApplicationExecutable,
        ),
        #[cfg(feature = "native-linked")]
        Program::new("/applications/executables/c_demo", c_demo::CDemoExecutable),
        #[cfg(feature = "native-linked")]
        Program::new(
            "/applications/executables/hexdump",
            hexdump::HexdumpExecutable,
        ),
    ]
}

/// The services of the features of this crate.
pub fn services() -> impl IntoIterator<Item = Service> {
    [
        // The build date stays until the first answer, and is also the floor of the answers.
        #[cfg(feature = "wifi")]
        Service::network_time(BUILD_EPOCH),
        #[cfg(feature = "multicast-dns")]
        Service::multicast_dns(),
        #[cfg(feature = "services")]
        packaged_services(),
        // A task of root: it gives each session the identity of its user.
        #[cfg(feature = "secure-shell-server")]
        Service::task("Secure shell server", secure_shell_server::run).needs_network(),
    ]
}

/// Uptime after a start of the packaged services, after which the start count
/// is cleared (decision 0095).
#[cfg(feature = "services")]
const SERVICE_STABLE_TIME: Duration = Duration::from_secs(10 * 60);

/// The services of the installed packages, unless too many starts had no stable run.
/// The board then tries again after a stable time.
#[cfg(feature = "services")]
fn packaged_services() -> Service {
    use drivers_espressif::power::service_guard;

    Service::new("Services", async |context, task| {
        let mut started = start_packaged_services(context, task).await;
        let guard = system::spawn(
            context.task_manager,
            task,
            "Service guard",
            async move |_| {
                loop {
                    task::Manager::sleep(SERVICE_STABLE_TIME).await;
                    service_guard::clear();
                    if started {
                        break;
                    }
                    started = start_packaged_services(context, task).await;
                }
            },
        )
        .await;
        guard.map_err(|error| format!("{error:?}"))
    })
}

/// Returns `false` if the guard skipped the services.
#[cfg(feature = "services")]
async fn start_packaged_services(
    context: &'static ExecutableContext,
    task: task::TaskIdentifier,
) -> bool {
    use drivers_espressif::power::service_guard;

    let limit = if cfg!(feature = "crash") {
        service_guard::START_LIMIT_WITH_CRASH_REPORTS
    } else {
        service_guard::START_LIMIT
    };
    if !service_guard::allow_start(limit) {
        log::warning!(
            "Packaged services are off after repeated resets. Correct the files in /system/services. The board tries again after 10 minutes"
        );
        return false;
    }
    if let Err(error) = xila::services::start(context, task).await {
        log::warning!("Failed to start packaged services ({error:?})");
    }
    true
}

/// Logs the use of each heap region. The size report of a board and the smoke tests
/// read these lines.
fn report_heap(memory: &MemoryReport) {
    let statistics = crate::heap().get_statistics();
    let internal_budget: usize = statistics
        .region_stats
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != PSRAM_REGION)
        .filter_map(|(_, region)| region.as_ref().map(|region| region.size))
        .sum();
    log::information!(
        "Xila heap: {} bytes used, {} free, {} total ({}-byte budget)",
        statistics.current_usage,
        statistics.size - statistics.current_usage,
        statistics.size,
        internal_budget
    );
    if memory.external.is_some() || statistics.region_stats.iter().flatten().count() > 1 {
        for (index, region) in statistics.region_stats.iter().enumerate() {
            if let Some(region) = region {
                if index == PSRAM_REGION {
                    log::information!(
                        "Xila heap region {index} (external PSRAM): {} bytes used, {} free, {} total",
                        region.used,
                        region.free,
                        region.size
                    );
                } else {
                    log::information!(
                        "Xila heap region {index} (internal SRAM): {} bytes used, {} free, {} total \
                         (of {} bytes of chip SRAM)",
                        region.used,
                        region.free,
                        region.size,
                        memory.internal_sram_size,
                    );
                }
            }
        }
    }
}

/// Gives the console to the person who types on it: waits until it sent the boot
/// report, unless nobody reads the port yet, then keeps the log quiet.
async fn quiet_console() {
    for _ in 0..BOOT_REPORT_DRAIN_ATTEMPTS {
        if console::is_output_idle() {
            break;
        }
        task::Manager::sleep(BOOT_REPORT_DRAIN_INTERVAL).await;
    }
    console::set_interactive(true);
}
