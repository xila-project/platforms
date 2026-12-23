//! The start of the system.

extern crate alloc;

use alloc::{boxed::Box, format, vec};
use core::time::Duration;

use drivers_nordic::{
    flash::InternalFlashDevice,
    random::RandomDevice,
    usb_console::{self, UsbConsoleConfig},
};
use xila::{
    authentication,
    executable::{self, Standard, mount_executables},
    file_system::{AccessFlags, CreateFlags, Flags, Path},
    little_fs, log,
    memory::ManagerTrait,
    memory_file_system, task, time, users,
    virtual_file_system::{self, AccessTimePolicy, File, MountOptions, mount_static},
};

use crate::board;

/// LittleFS cache: a divisor of the 4096-byte flash page.
const CACHE_SIZE: usize = 256;

/// When the firmware was built, in seconds since the Unix epoch.
const BUILD_EPOCH: i64 = {
    let digits = env!("XILA_BUILD_EPOCH").as_bytes();
    let mut value = 0;
    let mut index = 0;
    while index < digits.len() {
        value = value * 10 + (digits[index] - b'0') as i64;
        index += 1;
    }
    value
};

const SHELL_PATH: &str = "/system/executables/command_line_shell";

static TASK_MANAGER: task::Manager = task::Manager::new();

drivers_nordic::memory::instantiate_global_allocator!();

/// The developer-only handler for raw ELF files, with images in the SRAM heap.
#[cfg(feature = "native-dev")]
mod native {
    use drivers_nordic::executable_memory::ExecutableMemory;
    use xila::executable::{ExecutableFormat, NativeFormat};

    /// Usable coroutine stack of a native executable.
    const STACK_SIZE: usize = 8 * 1024;
    /// Largest ELF file the handler reads.
    const FILE_LIMIT: usize = 32 * 1024;
    /// Largest installed image.
    const IMAGE_LIMIT: usize = 32 * 1024;

    static MEMORY: ExecutableMemory =
        ExecutableMemory::new(&super::__DRIVERS_NORDIC_MEMORY_ALLOCATOR);

    // SAFETY: the handler exists only in developer builds, which run trusted ELF
    // files built for the current startup ABI. The firmware has one core, and the
    // executor never runs tasks from an interrupt.
    static FORMAT: NativeFormat =
        unsafe { NativeFormat::new(&MEMORY, STACK_SIZE, FILE_LIMIT, IMAGE_LIMIT) };

    pub static FORMATS: &[ExecutableFormat] = &[FORMAT.registration()];
}

#[cortex_m_rt::entry]
fn entry() -> ! {
    // The state a reset leaves, whatever the bootloader left.
    board::quiesce();
    board::stop_clocks();
    #[cfg(feature = "main-stack-report")]
    board::paint_main_stack();

    let (start, size) = board::heap_region();
    // SAFETY: the linker reserves this RAM for the heap, and nothing has
    // allocated yet.
    unsafe { __DRIVERS_NORDIC_MEMORY_ALLOCATOR.init(start, size) };

    // Start the monotonic clock before the executor reads it for task metrics.
    let mut configuration = embassy_nrf::config::Config::default();
    // USB needs the crystal; `init` waits for it.
    configuration.hfclk_source = embassy_nrf::config::HfclkSource::ExternalXtal;
    // The board has no 32.768 kHz crystal.
    configuration.lfclk_source = embassy_nrf::config::LfclkSource::InternalRC;
    // Leave the debug port as it is: the default would write `UICR.APPROTECT`.
    configuration.debug = embassy_nrf::config::Debug::NotConfigured;
    let peripherals = embassy_nrf::init(configuration);

    drivers_nordic::executor::instantiate_static_executor!().start(move |spawner| {
        let identifier = TASK_MANAGER.register_spawner(spawner).unwrap();
        TASK_MANAGER
            .spawn_on(
                spawner,
                task::Manager::ROOT_TASK_IDENTIFIER,
                "run",
                Some(identifier),
                move |_| run(&TASK_MANAGER, peripherals),
            )
            .expect("Failed to spawn startup task");
    })
}

async fn run(task_manager: &'static task::Manager, peripherals: embassy_nrf::Peripherals) {
    #[cfg(feature = "bring-up")]
    board::start_bootloader_fallback();

    let task = task_manager.get_current_task_identifier().await;

    // - Console: the only link to the outside.
    let serial_number: &'static str =
        Box::leak(format!("{:016X}", board::device_identifier()).into_boxed_str());
    let console = usb_console::new(
        peripherals.USBD,
        UsbConsoleConfig {
            // The test identifiers of pid.codes.
            vendor_id: 0x1209,
            product_id: 0x0001,
            manufacturer: Some("Xila"),
            product: Some("Xila on Arduino Nano 33 BLE"),
            serial_number: Some(serial_number),
            on_1200_bps_touch: Some(board::enter_bootloader),
        },
    )
    .expect("USB console already taken");
    #[cfg(feature = "log-ring")]
    {
        static LOG_RING: drivers_shared::log_ring::RingBuffer<1024> =
            drivers_shared::log_ring::RingBuffer::new();
        drivers_shared::log_ring::install(&LOG_RING);
    }
    log::initialize(&usb_console::LOGGER).expect("logger already set");
    let runner = console.runner;
    task_manager
        .spawn(task, "USB console", None, async move |_| runner.run().await)
        .await
        .expect("Failed to spawn the USB console");

    #[cfg(feature = "bring-up")]
    {
        while !usb_console::host_seen() {
            task::Manager::sleep(Duration::from_millis(50)).await;
        }
        // The time for the terminal to settle before the first line.
        task::Manager::sleep(Duration::from_millis(200)).await;
    }

    log::information!("Xila on Arduino Nano 33 BLE");
    #[cfg(feature = "crash-report")]
    {
        let mut crash_message = [0; 248];
        if let Some(message) = board::take_crash_message(&mut crash_message) {
            log::error!("The previous run crashed: {message}");
        }
    }
    #[cfg(feature = "watchdog")]
    {
        let reset_reason = embassy_nrf::pac::POWER.resetreas();
        if reset_reason.read().dog() {
            reset_reason.write(|reason| reason.set_dog(true));
            log::warning!("The watchdog reset the board");
        }
        let controller = drivers_nordic::watchdog::NordicWatchdog::new(peripherals.WDT);
        let timeout = Duration::from_secs(30);
        use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};

        static SUPERVISOR_STARTED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
        task_manager
            .spawn(task, "Watchdog", None, async move |_| {
                SUPERVISOR_STARTED.signal(());
                let Err(error) = task::watchdog::supervise(controller, timeout).await;
                log::error!("The watchdog did not start: {error}");
            })
            .await
            .expect("Failed to spawn the watchdog supervisor");
        // Both tasks run on this executor. Wait for the supervisor's first poll
        // to arm the watchdog before storage or device setup can block.
        SUPERVISOR_STARTED.wait().await;
    }

    // Let the console send the lines above before the start goes on: what
    // follows may crash before it yields.
    #[cfg(feature = "bring-up")]
    task::Manager::sleep(Duration::from_millis(500)).await;

    #[cfg(feature = "one_wire")]
    let one_wire = peripherals::one_wire::UartBus::new(
        drivers_nordic::peripherals::one_wire::NordicOneWirePort::new(
            peripherals.UARTE0,
            peripherals.P1_11,
            peripherals.P1_12,
        ),
    );
    let header = crate::header_peripherals::HeaderPeripherals {
        i2c: peripherals.TWISPI0,
        i2c_data: peripherals.P0_31,
        i2c_clock: peripherals.P0_02,
        spi: peripherals.SPI2,
        spi_clock: peripherals.P0_13,
        spi_data_out: peripherals.P1_01,
        spi_data_in: peripherals.P1_08,
        spi_select: peripherals.P1_02,
        uart: peripherals.UARTE1,
        uart_receive: peripherals.P1_10,
        uart_transmit: peripherals.P1_03,
        uart_timer: peripherals.TIMER2,
        uart_connection_start: peripherals.PPI_CH0,
        uart_connection_count: peripherals.PPI_CH1,
        uart_connection_group: peripherals.PPI_GROUP0,
        adc: peripherals.SAADC,
        adc_input: peripherals.P0_04,
        pwm: peripherals.PWM0,
        pwm_output: peripherals.P1_13,
    };

    // - Subsystems.
    let users_manager: &'static users::Manager = Box::leak(Box::new(users::Manager::new()));
    // No clock survives a power cycle, and the file system needs a date: start
    // from the build date until something sets a better one. The build date is
    // its own source, so it is never written back to a real-time clock.
    let time_manager: &'static time::Manager<'static> =
        Box::leak(Box::new(time::Manager::unsynchronized()));
    time_manager
        .set_realtime(time::RealtimeSample {
            timestamp: time::Timestamp::from_seconds(BUILD_EPOCH),
            source: time::ClockSource::BuildDate,
            resolution: Duration::from_secs(1),
            accuracy: None,
        })
        .expect("Invalid build date");

    // - Root file system, in the internal flash.
    let (storage_start, storage_size) = board::storage_region();
    let drive: &'static InternalFlashDevice = Box::leak(Box::new(
        InternalFlashDevice::new(peripherals.NVMC, storage_start, storage_size)
            .expect("Invalid storage region"),
    ));
    let little_file_system_options = little_fs::Options::new(CACHE_SIZE).set_block_cycles(500);
    let (file_system, formatted) =
        drivers_shared::root_file_system::mount(drive, little_file_system_options).await;

    let virtual_file_system: &'static virtual_file_system::VirtualFileSystem = Box::leak(Box::new(
        virtual_file_system::initialize_with_options(
            task_manager,
            users_manager,
            time_manager,
            file_system,
            MountOptions::new().with_access_time_policy(AccessTimePolicy::Never),
        )
        .expect("Failed to initialize the virtual file system"),
    ));
    virtual_file_system
        .mount_file_system(memory_file_system::FileSystem::new(), Path::DEVICES, task)
        .await
        .expect("Failed to mount the in-memory device file system");
    virtual_file_system::hierarchy::create_default_hierarchy(virtual_file_system, task)
        .await
        .expect("Failed to create the default hierarchy");
    virtual_file_system
        .mount_file_system(
            memory_file_system::FileSystem::new(),
            Path::SYSTEM_EXECUTABLES,
            task,
        )
        .await
        .expect("Failed to mount the in-memory executable file system");
    virtual_file_system::hierarchy::clear_temporary(virtual_file_system, task)
        .await
        .expect("Failed to clear temporary storage");

    let terminal: &'static mut drivers_shared::devices::TerminalInputDevice<
        usb_console::StandardInDevice,
        usb_console::StandardOutDevice,
    > = Box::leak(Box::new(drivers_shared::devices::TerminalInputDevice::new(
        usb_console::StandardInDevice,
        usb_console::StandardOutDevice,
    )));
    #[cfg(feature = "terminal-interrupt")]
    terminal.enable_interrupts(&drivers_shared::serial_console::INTERRUPT, task_manager);
    // The serial terminal needs `\r\n` to return to the first column.
    let output: &'static drivers_shared::devices::TerminalOutputDevice<
        usb_console::StandardOutDevice,
    > = Box::leak(Box::new(
        drivers_shared::devices::TerminalOutputDevice::new(usb_console::StandardOutDevice),
    ));
    let random: &'static RandomDevice = Box::leak(Box::new(RandomDevice::new(peripherals.RNG)));
    mount_static!(
        virtual_file_system,
        task,
        &[
            (&"/devices/standard_io/input", CharacterDevice, *terminal),
            (&"/devices/standard_io/output", CharacterDevice, *output),
            (&"/devices/standard_io/error", CharacterDevice, *output),
            (
                &"/devices/standard_io/null",
                CharacterDevice,
                drivers_core::NullDevice
            ),
            (
                &"/devices/time/clock",
                CharacterDevice,
                drivers_nordic::time::TimeDevice
            ),
            (&"/devices/random/source", CharacterDevice, *random),
            (
                &"/devices/compute/hasher",
                CharacterDevice,
                drivers_core::HashDevice
            ),
        ]
    )
    .await
    .expect("Failed to mount the devices");
    #[cfg(feature = "log-ring")]
    drivers_shared::log_ring::mount(virtual_file_system, task)
        .await
        .expect("Failed to mount the log device");
    drivers_peripherals::mount_peripheral(
        virtual_file_system,
        task,
        xila::lifecycle::POWER_DEVICE_PATH,
        drivers_peripherals::power::PowerHandle::new(board::BoardPower),
    )
    .await
    .expect("Failed to mount the power device");
    #[cfg(feature = "watchdog")]
    drivers_peripherals::mount_peripheral(
        virtual_file_system,
        task,
        device::watchdog::WATCHDOG_PATH,
        drivers_peripherals::watchdog::WatchdogHandle::new(),
    )
    .await
    .expect("Failed to mount the watchdog device");
    crate::pins::mount_gpio_pins(virtual_file_system, task)
        .await
        .expect("Failed to mount GPIO pins");
    #[cfg(feature = "one_wire")]
    drivers_peripherals::one_wire::mount_one_wire(virtual_file_system, task, "one_wire0", one_wire)
        .await
        .expect("Failed to mount the 1-Wire bus");
    header
        .mount(virtual_file_system, task)
        .await
        .expect("Failed to mount the header peripherals");

    // - Accounts. A file system this start just formatted is a first
    // installation: only then is the seed marker written, so that the first
    // login creates the first account.
    if formatted {
        let mut marker = File::open(
            virtual_file_system,
            task,
            authentication::seed::SEED_PENDING_PATH,
            Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None),
        )
        .await
        .expect("Failed to mark the first installation");
        marker
            .write(authentication::seed::SEED_PENDING_CONTENT)
            .await
            .expect("Failed to mark the first installation");
        marker
            .close(virtual_file_system)
            .await
            .expect("Failed to mark the first installation");
    }
    authentication::seed::initialize_seeded(&authentication::Context {
        virtual_file_system,
        task_manager,
        users_manager,
        task,
    })
    .await
    .expect("Failed to load the accounts");

    // - Executables.
    let executable_context: &'static executable::ExecutableContext =
        Box::leak(Box::new(executable::ExecutableContext {
            #[cfg(feature = "native-dev")]
            formats: native::FORMATS,
            ..executable::ExecutableContext::new(
                task_manager,
                users_manager,
                virtual_file_system,
                time_manager,
            )
        }));
    mount_executables!(
        executable_context,
        virtual_file_system,
        task,
        &[
            (&SHELL_PATH, command_line_shell::ShellExecutable),
            #[cfg(feature = "development_transfer")]
            (
                &"/applications/executables/transfer",
                transfer_application::TransferExecutable
            ),
        ]
    )
    .await
    .expect("Failed to mount the executables");

    // `sudo` starts programs of `/applications/executables` only, so the root
    // shell is there too. That directory is persistent: a failure here does not
    // stop the start-up.
    let mounted = mount_executables!(
        executable_context,
        virtual_file_system,
        task,
        &[(
            &"/applications/executables/command_line_shell",
            command_line_shell::ShellExecutable
        )]
    )
    .await;
    if let Err(error) = mounted {
        log::warning!("Xila: cannot mount the root shell: {error}");
    }

    #[cfg(feature = "native-linked")]
    {
        mount_application_executable(
            executable_context,
            virtual_file_system,
            task,
            "/applications/executables/c_demo",
            c_demo::CDemoExecutable,
        )
        .await;
        mount_application_executable(
            executable_context,
            virtual_file_system,
            task,
            "/applications/executables/hexdump",
            hexdump::HexdumpExecutable,
        )
        .await;
    }

    #[cfg(any(
        feature = "development_transfer",
        feature = "native-dev",
        feature = "native-linked"
    ))]
    const PATHS: &str = "/system/executables:/applications/executables";
    #[cfg(not(any(
        feature = "development_transfer",
        feature = "native-dev",
        feature = "native-linked"
    )))]
    const PATHS: &str = "/system/executables";
    task_manager
        .set_environment_variable(task, "PATH", PATHS)
        .expect("Failed to set the environment");
    task_manager
        .set_environment_variable(task, "Host", "xila")
        .expect("Failed to set the environment");

    // No time zone: nothing on this board reads `TZ` (no Settings and no
    // `time_zone` command), and the 4,960 bytes that loading it costs are kept
    // for the 448 KiB flash region.

    // Root and the sudo group may use the power device, and therefore
    // request a restart through the lifecycle subsystem.
    virtual_file_system
        .set_ownership(
            task,
            xila::lifecycle::POWER_DEVICE_PATH,
            None,
            Some(users::names::SUDO_GROUP_IDENTIFIER),
        )
        .await
        .expect("Failed to delegate the power device");
    virtual_file_system
        .set_permissions(
            task,
            xila::lifecycle::POWER_DEVICE_PATH,
            xila::file_system::Permissions::from_octal(0o660).unwrap(),
        )
        .await
        .expect("Failed to restrict the power device");

    log::information!(
        "File system ready (formatted: {formatted}); heap: {} bytes used, {} free",
        __DRIVERS_NORDIC_MEMORY_ALLOCATOR.get_used(),
        __DRIVERS_NORDIC_MEMORY_ALLOCATOR.get_free()
    );

    // A start that got this far is not a crash loop.
    board::mark_stable();

    // - The shell, again whenever a session ends, until a lifecycle request.
    let services = task_manager.get_children(task).unwrap_or_default();
    while xila::lifecycle::SYSTEM.is_running() {
        #[cfg(feature = "main-stack-report")]
        board::log_main_stack_high_water();
        let standard = Standard::open(
            &"/devices/standard_io/input",
            &"/devices/standard_io/output",
            &"/devices/standard_io/error",
            task,
            virtual_file_system,
            executable_context,
        )
        .await
        .expect("Failed to open the console");
        let shell = executable::execute(executable_context, SHELL_PATH, vec![], standard, None)
            .await
            .expect("Failed to start the shell");
        let status = shell.join().await;
        log::information!("The shell ended with status {status}");
    }

    // A privileged `reboot` ended the session: stop, commit, then reset.
    let supervisor = xila::lifecycle::Supervisor {
        virtual_file_system,
        time_manager,
        task,
        services: &services,
        budget: Duration::from_secs(5),
    };
    if let Err(error) = supervisor.run(&xila::lifecycle::SYSTEM, &mut ()).await {
        log::error!("Shutdown failed: {error}; resources are retained");
    }
}

#[cfg(feature = "native-linked")]
async fn mount_application_executable(
    context: &'static executable::ExecutableContext,
    virtual_file_system: &'static virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    path: &'static str,
    executable: impl executable::ExecutableTrait + 'static,
) {
    use xila::file_system::{Kind, Permissions};

    match virtual_file_system
        .get_statistics_for_task(task, &path)
        .await
    {
        Ok(statistics) if statistics.kind == Kind::CharacterDevice => {
            if let Err(error) = virtual_file_system.remove(task, path).await {
                log::warning!("Xila: {path} is not mounted: cannot replace the old entry: {error}");
                return;
            }
        }
        Ok(statistics) => {
            log::warning!(
                "Xila: {path} is not mounted: it holds a {:?}, which is kept",
                statistics.kind
            );
            return;
        }
        Err(xila::io_error::Kind::NotFound) => {}
        Err(error) => {
            log::warning!("Xila: {path} is not mounted: {error}");
            return;
        }
    }
    let wrapper = executable::ExecutableWrapper::new(executable, context);
    if let Err(error) = virtual_file_system
        .mount_character_device(task, path, wrapper)
        .await
    {
        log::warning!("Xila: {path} is not mounted: {error}");
        return;
    }
    if let Err(error) = virtual_file_system
        .set_permissions(task, path, Permissions::EXECUTABLE)
        .await
    {
        log::warning!("Xila: {path} cannot be made executable: {error}");
    }
}
