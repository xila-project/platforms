//! The start of the system.

extern crate alloc;

use alloc::{boxed::Box, vec};
use core::time::Duration;

use drivers_stmicroelectronics::{
    block_device::NorFlashDevice, console, n25q128a::N25q128a, power::SystemPower,
    random::RandomDevice,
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

use crate::board::{self, Board};

/// LittleFS cache: a divisor of the 4096-byte erase block of the flash.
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

drivers_stmicroelectronics::memory::instantiate_global_allocator!();

#[cortex_m_rt::entry]
fn entry() -> ! {
    // The console logger reads the clock, which this starts.
    let board = board::initialize(&__DRIVERS_STMICROELECTRONICS_MEMORY_ALLOCATOR);
    #[cfg(feature = "test-stack-overflow")]
    board::overflow_stack(0);

    drivers_stmicroelectronics::executor::instantiate_static_executor!().start(move |spawner| {
        let identifier = TASK_MANAGER.register_spawner(spawner).unwrap();
        TASK_MANAGER
            .spawn_on(
                spawner,
                task::Manager::ROOT_TASK_IDENTIFIER,
                "run",
                Some(identifier),
                move |_| run(&TASK_MANAGER, board),
            )
            .expect("Failed to spawn startup task");
    })
}

async fn run(task_manager: &'static task::Manager, board: Board) {
    let task = task_manager.get_current_task_identifier().await;

    // - Console: the only link to the outside.
    #[cfg(feature = "log-ring")]
    {
        static LOG_RING: drivers_shared::log_ring::RingBuffer<4096> =
            drivers_shared::log_ring::RingBuffer::new();
        drivers_shared::log_ring::install(&LOG_RING);
    }
    log::initialize(&console::LOGGER).expect("logger already set");
    let (transmit, receive) = board.console.split();
    task_manager
        .spawn(task, "Console", None, async move |_| {
            console::run(receive, transmit).await
        })
        .await
        .expect("Failed to spawn the console");

    log::information!("Xila on STM32F746G-DISCO");
    #[cfg(feature = "watchdog")]
    {
        let reset_flags = embassy_stm32::pac::RCC.csr();
        if reset_flags.read().wdgrstf() {
            reset_flags.modify(|flags| flags.set_rmvf(true));
            log::warning!("The watchdog reset the board");
        }
        let controller = drivers_stmicroelectronics::watchdog::StWatchdog::new(board.watchdog);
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
    let flash = N25q128a::new(board.flash).expect("No QSPI flash");
    #[cfg(feature = "code_store")]
    let (flash, mut code_region) = crate::code_store::split(flash);
    let drive: &'static NorFlashDevice<_> = Box::leak(Box::new(NorFlashDevice::new(flash)));
    #[cfg(feature = "code_store")]
    crate::code_store::prepare(&mut code_region, drive);
    let little_file_system_options = little_fs::Options::new(CACHE_SIZE).set_block_cycles(500);
    let (file_system, formatted) =
        drivers_shared::root_file_system::mount(drive, little_file_system_options).await;
    // The loader of the applications takes the store when it exists (core#689).
    #[cfg(feature = "code_store")]
    let _code_store = crate::code_store::open(code_region);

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
        console::StandardInputDevice,
        console::StandardOutputDevice,
    > = Box::leak(Box::new(drivers_shared::devices::TerminalInputDevice::new(
        console::StandardInputDevice,
        console::StandardOutputDevice,
    )));
    #[cfg(feature = "terminal-interrupt")]
    terminal.enable_interrupts(&console::INTERRUPT, task_manager);
    // The serial terminal needs `\r\n` to return to the first column.
    let output: &'static drivers_shared::devices::TerminalOutputDevice<
        console::StandardOutputDevice,
    > = Box::leak(Box::new(
        drivers_shared::devices::TerminalOutputDevice::new(console::StandardOutputDevice),
    ));
    let random: &'static RandomDevice = Box::leak(Box::new(RandomDevice::new(board.random)));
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
                drivers_stmicroelectronics::time::TimeDevice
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
        drivers_peripherals::power::PowerHandle::new(SystemPower),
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
        __DRIVERS_STMICROELECTRONICS_MEMORY_ALLOCATOR.get_used(),
        __DRIVERS_STMICROELECTRONICS_MEMORY_ALLOCATOR.get_free()
    );

    #[cfg(feature = "test-code-store")]
    if let Some(store) = _code_store {
        let heap_used = || __DRIVERS_STMICROELECTRONICS_MEMORY_ALLOCATOR.get_used();
        crate::code_store_test::run(store, virtual_file_system, task, heap_used).await;
    }

    // - The shell, again whenever a session ends, until a lifecycle request.
    let services = task_manager.get_children(task).unwrap_or_default();
    // From now on a person may be typing on the console: keep the log quiet.
    console::set_interactive(true);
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

    console::set_interactive(false);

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
