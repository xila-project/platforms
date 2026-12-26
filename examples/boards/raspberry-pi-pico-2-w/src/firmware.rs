//! The start of the system.

extern crate alloc;

#[cfg(not(feature = "uart-console"))]
use alloc::format;
use alloc::{boxed::Box, vec};
use core::time::Duration;

use drivers_raspberry_pi::{console, flash::FlashPartitionDevice, random::RandomDevice};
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

/// LittleFS cache: a divisor of the 4096-byte erase block.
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

drivers_raspberry_pi::memory::instantiate_global_allocator!();

type StorageDevice = FlashPartitionDevice<{ board::FLASH_SIZE }>;

#[cortex_m_rt::entry]
fn entry() -> ! {
    board::allow_fault_handlers_past_the_stack_limit();
    let (start, size) = board::heap_region();
    // SAFETY: the linker reserves this RAM for the heap, and nothing has
    // allocated yet.
    unsafe { __DRIVERS_RASPBERRY_PI_MEMORY_ALLOCATOR.init(start, size) };

    // The default configuration runs the system clock at 150 MHz and the USB
    // clock at 48 MHz from the 12 MHz crystal, and starts the time driver
    // before the executor reads it for task metrics.
    let peripherals = embassy_rp::init(embassy_rp::config::Config::default());

    drivers_raspberry_pi::executor::instantiate_static_executor!().start(move |spawner| {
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

async fn run(task_manager: &'static task::Manager, peripherals: embassy_rp::Peripherals) {
    let task = task_manager.get_current_task_identifier().await;

    // - Console: the only link to the outside.
    #[cfg(not(feature = "uart-console"))]
    {
        let serial_number: &'static str =
            Box::leak(format!("{:016X}", board::device_identifier()).into_boxed_str());
        let console = console::new_usb(
            peripherals.USB,
            console::UsbConsoleConfig {
                // The test identifiers of pid.codes.
                vendor_id: 0x1209,
                product_id: 0x0001,
                manufacturer: Some("Xila"),
                product: Some("Xila on Raspberry Pi Pico 2 W"),
                serial_number: Some(serial_number),
                on_1200_bps_touch: Some(board::enter_bootloader),
            },
        )
        .expect("USB console already taken");
        let runner = console.runner;
        task_manager
            .spawn(task, "USB console", None, async move |_| runner.run().await)
            .await
            .expect("Failed to spawn the USB console");
    }
    #[cfg(feature = "uart-console")]
    {
        let runner = console::new_uart(
            peripherals.UART0,
            peripherals.PIN_0,
            peripherals.PIN_1,
            Box::leak(Box::new([0; 32])),
            Box::leak(Box::new([0; 32])),
        )
        .expect("UART console already taken");
        task_manager
            .spawn(task, "UART console", None, async move |_| {
                runner.run().await
            })
            .await
            .expect("Failed to spawn the UART console");
    }
    #[cfg(feature = "log-ring")]
    {
        static LOG_RING: drivers_shared::log_ring::RingBuffer<4096> =
            drivers_shared::log_ring::RingBuffer::new();
        drivers_shared::log_ring::install(&LOG_RING);
    }
    log::initialize(&console::LOGGER).expect("logger already set");

    log::information!("Xila on Raspberry Pi Pico 2 W");
    #[cfg(feature = "crash-report")]
    {
        let mut crash_message = [0; 248];
        if let Some(message) = board::take_crash_message(&mut crash_message) {
            log::error!("The previous run crashed: {message}");
        }
    }
    #[cfg(feature = "watchdog")]
    {
        if drivers_raspberry_pi::reset::take_watchdog_timeout() {
            log::warning!("The watchdog reset the board");
        }
        let controller =
            drivers_raspberry_pi::watchdog::RaspberryPiWatchdog::new(peripherals.WATCHDOG);
        // The counter of the RP2350 watchdog holds at most 16.7 s.
        let timeout = Duration::from_secs(8);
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

    // - Root file system, in the QSPI flash.
    let (storage_address, storage_size) = board::storage_region();
    let drive: &'static StorageDevice = Box::leak(Box::new(
        StorageDevice::new(peripherals.FLASH, storage_address, storage_size)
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
        console::StandardInDevice,
        console::StandardOutDevice,
    > = Box::leak(Box::new(drivers_shared::devices::TerminalInputDevice::new(
        console::StandardInDevice,
        console::StandardOutDevice,
    )));
    #[cfg(feature = "terminal-interrupt")]
    terminal.enable_interrupts(&drivers_shared::serial_console::INTERRUPT, task_manager);
    // The serial terminal needs `\r\n` to return to the first column.
    let output: &'static drivers_shared::devices::TerminalOutputDevice<console::StandardOutDevice> =
        Box::leak(Box::new(
            drivers_shared::devices::TerminalOutputDevice::new(console::StandardOutDevice),
        ));
    let random: &'static RandomDevice = Box::leak(Box::new(RandomDevice::new(peripherals.TRNG)));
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
                drivers_raspberry_pi::time::TimeDevice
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
        drivers_peripherals::power::PowerHandle::new(drivers_raspberry_pi::reset::Power),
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
    if let Err(error) = authentication::seed::initialize_seeded(&authentication::Context {
        virtual_file_system,
        task_manager,
        users_manager,
        task,
    })
    .await
    {
        log::error!("Failed to load the accounts: {error}");
    }

    // - Executables.
    let executable_context: &'static executable::ExecutableContext =
        Box::leak(Box::new(executable::ExecutableContext::new(
            task_manager,
            users_manager,
            virtual_file_system,
            time_manager,
        )));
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

    // `sudo` runs programs of `/applications/executables` only, so `transfer`
    // is mounted there.
    #[cfg(feature = "development_transfer")]
    const PATHS: &str = "/system/executables:/applications/executables";
    #[cfg(not(feature = "development_transfer"))]
    const PATHS: &str = "/system/executables";
    task_manager
        .set_environment_variable(task, "PATH", PATHS)
        .expect("Failed to set the environment");
    task_manager
        .set_environment_variable(task, "Host", "xila")
        .expect("Failed to set the environment");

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
        __DRIVERS_RASPBERRY_PI_MEMORY_ALLOCATOR.get_used(),
        __DRIVERS_RASPBERRY_PI_MEMORY_ALLOCATOR.get_free()
    );

    // A start that got this far is not a crash loop.
    board::mark_stable();

    // - The shell, again whenever a session ends, until a lifecycle request.
    let services = task_manager.get_children(task).unwrap_or_default();
    while xila::lifecycle::SYSTEM.is_running() {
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
