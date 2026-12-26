//! The Espressif firmware shared by every board.
//!
//! A board crate initializes its chip, builds a [`Board`] description and calls
//! [`run`]. The firmware then starts Xila: the console, the memory report, the
//! subsystems, LittleFS on the board's storage partition, the devices, the
//! accounts, the executables and the sessions, and finally the lifecycle
//! supervisor. The board description provides board-specific devices and
//! services.
//!
//! The board crate selects the chip: it enables exactly one chip feature of
//! esp-hal, `xila-drivers-espressif` and the bootloader crate.
//! It also provides the panic handler and the application descriptor.
#![no_std]
#![cfg(all(
    target_os = "none",
    any(target_arch = "xtensa", target_arch = "riscv32")
))]

extern crate alloc;

mod applications;
#[cfg(feature = "display")]
pub mod backlight;
mod board;
#[cfg(feature = "crash")]
pub mod crash;
mod flash;
#[cfg(feature = "display")]
pub mod graphics;
#[cfg(feature = "i2s-board-test")]
mod i2s_board_test;
#[cfg(feature = "native-dev")]
pub mod native;
#[cfg(feature = "display")]
pub mod panel;
pub mod panic;
// This test exercises the compiler atomics used by PSRAM-capable boards.
#[cfg(target_has_atomic = "ptr")]
pub mod psram_self_test;
mod sd_card;
pub mod session;

#[cfg(feature = "power-management")]
mod power_configuration;

use alloc::{boxed::Box, vec::Vec};
use core::{cell::RefCell, mem::MaybeUninit, pin::Pin, ptr::addr_of_mut, time::Duration};

use critical_section::Mutex;
use drivers_espressif::{
    console,
    memory::{MemoryManager, PSRAM_REGION},
    power::BoardPower,
    real_time_clock::InternalRealTimeClock,
    time::TimeDevice,
};
use xila::{
    authentication,
    executable::{self, mount_executables},
    file_system::{AccessFlags, CreateFlags, Flags, Path},
    little_fs, log, memory_file_system, task, time, users,
    virtual_file_system::{self, AccessTimePolicy, File, MountOptions, mount_static},
};

#[cfg(feature = "display")]
pub use board::AsynchronousFlush;
#[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
pub use board::WasmRunner;
#[cfg(feature = "can")]
pub use board::can_controller;
pub use board::{Board, Display, ExternalMemory, MemoryReport, StoragePartition, parse_decimal};
pub use drivers_espressif;
/// The board installs its ring with [`install_log_ring`].
#[cfg(feature = "log-ring")]
pub use drivers_shared::log_ring;
pub use sd_card::{OpenedSdCard, SdCardSlot};
#[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
pub use wasm;

/// The static internal heap reservation.
#[cfg(not(feature = "wifi"))]
pub const HEAP_SIZE: usize = 256 * 1024;
// The radio and scheduler add internal code and data. Leave room for the
// executor's main stack in the shared instruction/data SRAM bank.
#[cfg(feature = "wifi")]
pub const HEAP_SIZE: usize = 188 * 1024;
static mut HEAP: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];

// The size of the reclaimed region comes from esp-bootloader-esp-idf, which
// defines it in the linker scripts. On the ESP32-S3 and the ESP32-P4 it leaves
// out the top 8 KiB, the stack that the ROM gives the second CPU (esp-hal#6986).
const RECLAIMED_HEAP_SIZE: usize = {
    let size = esp_bootloader_esp_idf::RECLAIMED_MEMORY_SIZE;
    #[cfg(feature = "native-dev")]
    let size = {
        assert!(size >= native::ARENA_SIZE);
        size - native::ARENA_SIZE
    };
    size
};

// The linker places this buffer and the native executable arena in separate
// ranges within the same section. It rejects a reservation that exceeds DRAM2.
#[esp_hal::ram(reclaimed)]
static mut RECLAIMED_HEAP: [MaybeUninit<u8>; RECLAIMED_HEAP_SIZE] =
    [MaybeUninit::uninit(); RECLAIMED_HEAP_SIZE];

/// LittleFS cache: a divisor of the 4096-byte flash page.
const CACHE_SIZE: usize = 256;

/// When the firmware was built, in seconds since the Unix epoch. The minimum
/// timestamp a real-time clock reading must reach to seed UTC, and the fallback
/// epoch itself when no clock is available. It is also the floor of
/// [`internal_real_time_clock`].
const BUILD_EPOCH: u64 = parse_decimal(env!("XILA_BUILD_EPOCH"));

/// [`BUILD_EPOCH`] as a signed number. The conversion is a constant, because a
/// conversion in two functions keeps its check and its message in the image.
const SIGNED_BUILD_EPOCH: i64 = {
    assert!(
        BUILD_EPOCH <= i64::MAX as u64,
        "the build epoch fits in an i64"
    );
    BUILD_EPOCH as i64
};

/// The build date as a UTC timestamp: the initial clock value at boot, the
/// floor for real-time clock readings that may seed UTC, and the floor for
/// answers from the network.
fn build_date() -> time::Timestamp {
    time::Timestamp::from_seconds(SIGNED_BUILD_EPOCH)
}

/// Set up the internal real-time clock of the chip for [`Board::real_time_clock`].
/// It rejects a time before the build date. Call it after [`initialize_heap`].
#[inline]
pub fn internal_real_time_clock(
    timer: esp_hal::peripherals::RTC_TIMER<'static>,
) -> &'static InternalRealTimeClock {
    Box::leak(Box::new(InternalRealTimeClock::new(
        esp_hal::rtc_cntl::Rtc::new(timer),
        SIGNED_BUILD_EPOCH,
    )))
}

/// Keep the recent log lines in a static buffer of `$capacity` bytes, a power of
/// two. The board calls it one time, before [`run`]. Without the `log-ring`
/// feature, it adds nothing.
///
/// This is a macro because the size of a static cannot come from a parameter.
#[cfg(feature = "log-ring")]
#[macro_export]
macro_rules! install_log_ring {
    ($capacity:literal) => {{
        static LOG_RING: $crate::log_ring::RingBuffer<$capacity> =
            $crate::log_ring::RingBuffer::new();
        $crate::log_ring::install(&LOG_RING);
    }};
}

/// Without the `log-ring` feature, this adds nothing.
#[cfg(not(feature = "log-ring"))]
#[macro_export]
macro_rules! install_log_ring {
    ($capacity:literal) => {};
}

/// The command-line shell, which every board mounts.
pub const SHELL_PATH: &str = "/system/executables/command_line_shell";

/// The graphical shell, mounted when the firmware has the `graphical-shell` feature.
pub const GRAPHICAL_SHELL_PATH: &str = "/system/executables/graphical_shell";

/// The WebAssembly runtime, mounted when the firmware has the `wasm-engine-wasmi` or
/// `wasm-engine-wamr` feature.
pub const WASM_PATH: &str = "/applications/executables/wasm";

/// How long the startup task waits for the boot report to reach the console
/// before it starts the sessions: at most 50 checks, 2 seconds in all.
const BOOT_REPORT_DRAIN_ATTEMPTS: usize = 50;
const BOOT_REPORT_DRAIN_INTERVAL: Duration = Duration::from_millis(40);

/// How often the startup task checks for a lifecycle request.
const LIFECYCLE_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Uptime after a start of the packaged services, after which the start count
/// is cleared (decision 0095).
#[cfg(feature = "services")]
const SERVICE_STABLE_TIME: Duration = Duration::from_secs(10 * 60);

/// Start the packaged services, unless too many starts had no stable run.
/// Returns `false` if the guard skipped them.
#[cfg(feature = "services")]
async fn start_packaged_services(
    context: &'static executable::ExecutableContext,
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

static TASK_MANAGER: task::Manager = task::Manager::new();

#[cfg(not(feature = "wifi"))]
drivers_espressif::instantiate_global_allocator!();
// Prefer PSRAM for ordinary allocations when present to reserve internal
// memory for the radio and other allocations with hardware constraints.
#[cfg(feature = "wifi")]
static __DRIVERS_ESPRESSIF_MEMORY_ALLOCATOR: MemoryManager =
    MemoryManager::with_large_allocation_threshold(Some(0));
#[cfg(feature = "wifi")]
drivers_espressif::instantiate_global_allocator!(&__DRIVERS_ESPRESSIF_MEMORY_ALLOCATOR);

static BOARD: Mutex<RefCell<Option<Board>>> = Mutex::new(RefCell::new(None));

/// Registers the static and reclaimed internal heap reservations. Returns the
/// allocator so the board can add PSRAM. Call once after the bootloader handoff.
pub fn initialize_heap() -> &'static MemoryManager {
    console::paint_main_stack();
    let heap = heap();
    // SAFETY: the reservation is static SRAM that only the allocator uses;
    // `init_internal` fails when called a second time.
    assert!(
        unsafe { heap.init_internal(addr_of_mut!(HEAP).cast(), HEAP_SIZE) },
        "The heap was already initialized"
    );
    initialize_reclaimed_heap(heap);
    heap
}

/// Uses a board-provided internal SRAM reservation in place of the default.
///
/// # Safety
///
/// The reservation must be in DMA-capable internal data SRAM that remains
/// accessible during flash operations. Call once after the bootloader handoff.
pub unsafe fn initialize_heap_from_slice(
    reservation: &'static mut [MaybeUninit<u8>],
) -> &'static MemoryManager {
    console::paint_main_stack();
    let heap = heap();
    assert!(
        unsafe { heap.init_internal_from_slice(reservation) },
        "Could not initialize the internal heap"
    );
    initialize_reclaimed_heap(heap);
    heap
}

fn initialize_reclaimed_heap(heap: &MemoryManager) {
    if RECLAIMED_HEAP_SIZE != 0 {
        // SAFETY: The linker reserves this exclusive range in reclaimed SRAM.
        // Each caller initializes the main region first, which rejects a second call.
        // So this is the only reference to the static.
        let region = unsafe { (&raw mut RECLAIMED_HEAP).as_mut_unchecked() };
        assert!(
            unsafe { heap.init_reclaimed_internal(region) },
            "Could not register reclaimed internal SRAM"
        );
    }
}

/// The allocator behind the global heap.
pub fn heap() -> &'static MemoryManager {
    &__DRIVERS_ESPRESSIF_MEMORY_ALLOCATOR
}

#[cfg(any(feature = "native-dev", feature = "native-linked"))]
unsafe fn allocate_stack(layout: core::alloc::Layout) -> *mut u8 {
    use xila::memory::ManagerTrait as _;

    // SAFETY: `heap()` is initialized before `run()`. Requesting
    // `CapabilityFlags::AlwaysAccessible` guarantees internal SRAM (never
    // PSRAM), keeping coroutine stacks valid and accessible across flash
    // operations and interrupts.
    unsafe { heap().allocate(xila::memory::CapabilityFlags::AlwaysAccessible, layout) }
        .map_or(core::ptr::null_mut(), core::ptr::NonNull::as_ptr)
}

#[cfg(any(feature = "native-dev", feature = "native-linked"))]
unsafe fn deallocate_stack(ptr: *mut u8, layout: core::alloc::Layout) {
    use xila::memory::ManagerTrait as _;

    if let Some(ptr) = core::ptr::NonNull::new(ptr) {
        // SAFETY: `ptr` was allocated by `allocate_stack` from `heap()` with
        // the exact matching `layout`.
        unsafe { heap().deallocate(ptr, layout) };
    }
}

#[cfg(feature = "wifi")]
static WIFI: Mutex<RefCell<Option<drivers_espressif::wifi::Hardware>>> =
    Mutex::new(RefCell::new(None));

/// Starts Xila and makes the board's optional Espressif radio available after mounting storage.
#[cfg(feature = "wifi")]
pub fn run_with_wifi(board: Board, radio: drivers_espressif::wifi::Hardware) -> ! {
    critical_section::with(|section| WIFI.borrow(section).replace(Some(radio)));
    run(board)
}

/// Starts Xila on `board`. Call it from the board's entry point, after
/// [`initialize_heap`] and the time driver.
pub fn run(board: Board) -> ! {
    critical_section::with(|section| {
        let previous = BOARD.borrow(section).borrow_mut().replace(board);
        assert!(previous.is_none(), "The firmware was already started");
    });
    start();
    unreachable!()
}

/// How long the bootsplash stays on screen at least, so its animation is seen.
#[cfg(feature = "boot-splash")]
const BOOTSPLASH_MINIMUM_DURATION: Duration = Duration::from_secs(1);

#[xila::task::run(
    executor = drivers_espressif::executor::Executor::take(),
    manager = &TASK_MANAGER
)]
async fn start(task_manager: &'static task::Manager) {
    let task = task_manager.get_current_task_identifier().await;
    // This task never ends, and a future keeps the size of its largest state.
    // Give each large state its own heap block, which is free again while the
    // sessions run.
    let System {
        time_manager,
        virtual_file_system,
        #[cfg(feature = "services")]
        executable_context,
        services,
        #[cfg(feature = "services")]
        mut services_unstable,
    } = boxed(|| start_system(task_manager, task)).await;

    #[cfg(feature = "crash")]
    let mut stable = false;
    while xila::lifecycle::SYSTEM.is_running() {
        #[cfg(feature = "crash")]
        if !stable {
            stable = crash::mark_stable();
        }
        #[cfg(feature = "services")]
        if let Some((since, started)) = services_unstable
            && time_manager.monotonic_now().saturating_sub(since) >= SERVICE_STABLE_TIME
        {
            drivers_espressif::power::service_guard::clear();
            // Skipped services start now, with a new stable time.
            services_unstable = if started {
                None
            } else {
                Some((
                    time_manager.monotonic_now(),
                    boxed(|| start_packaged_services(executable_context, task)).await,
                ))
            };
        }
        task::Manager::sleep(LIFECYCLE_POLL_INTERVAL).await;
    }
    console::set_interactive(false);

    // A privileged `reboot` was requested: stop, commit, then reset.
    let supervisor = xila::lifecycle::Supervisor {
        virtual_file_system,
        time_manager,
        task,
        services: &services,
        budget: Duration::from_secs(5),
    };
    let hook = &mut ();
    if let Err(error) = boxed(|| supervisor.run(&xila::lifecycle::SYSTEM, hook)).await {
        log::error!("Shutdown failed: {error}; resources are retained");
    }
}

/// Builds a future in its own heap block and hides its type.
///
/// The compiler can join the code of a future with the task that awaits it. The
/// stack frame of the task then has the size of its largest step, also while
/// another step runs. A virtual call keeps each step in its own frame.
#[inline(never)]
pub(crate) fn boxed<'a, F: Future + 'a>(
    build: impl FnOnce() -> F,
) -> Pin<Box<dyn Future<Output = F::Output> + 'a>> {
    Box::pin(build())
}

/// What the start-up task keeps after the start.
struct System {
    time_manager: &'static time::Manager<'static>,
    virtual_file_system: &'static virtual_file_system::VirtualFileSystem,
    #[cfg(feature = "services")]
    executable_context: &'static executable::ExecutableContext,
    /// The runtime services, which stop after the sessions.
    services: Vec<task::TaskIdentifier>,
    /// The time of the last start attempt of the packaged services until its
    /// stable run, and whether they started (decision 0095).
    #[cfg(feature = "services")]
    services_unstable: Option<(Duration, bool)>,
}

/// Starts the console, the subsystems, the devices, the executables and the
/// sessions.
async fn start_system(task_manager: &'static task::Manager, task: task::TaskIdentifier) -> System {
    let board = critical_section::with(|section| BOARD.borrow(section).borrow_mut().take())
        .expect("The board was already taken");
    let Board {
        name,
        #[cfg(feature = "crash")]
        pending_crash,
        console: console_port,
        flash,
        storage,
        random_device,
        has_entropy_source,
        check_random_device,
        memory,
        #[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
        wasm_runner,
        memory_check,
        system_check,
        sd_card,
        #[cfg(feature = "speaker")]
        speaker,
        #[cfg(feature = "i2s")]
        i2s,
        display,
        #[cfg(feature = "gpio")]
        gpio,
        #[cfg(feature = "can")]
        can,
        #[cfg(feature = "analog-input")]
        adc,
        #[cfg(feature = "dac")]
        dac,
        #[cfg(feature = "pwm")]
        pwm,
        #[cfg(feature = "one_wire")]
        one_wire,
        real_time_clock,
        #[cfg(feature = "usb-human-interface")]
        human_interface,
        #[cfg(feature = "watchdog")]
        watchdog,
        sessions,
    } = board;

    // - Console: serial input, output and logging over the board's port.
    log::initialize(&console::LOGGER).expect("Failed to initialize logger");
    #[cfg(feature = "usb-device-status")]
    let usb_console = matches!(&console_port, console::ConsolePort::UsbComposite);
    // The task keeps one pointer: a closure that captures the runner would
    // keep it beside its future.
    let console_runner = Box::pin(console::ConsoleRunner::new(console_port).run());
    task_manager
        .spawn(task, "Serial console", None, move |_| console_runner)
        .await
        .expect("Failed to spawn the serial console");

    log::information!("Xila ESP32 startup");
    log::information!("Xila: board {name}");
    #[cfg(feature = "watchdog")]
    {
        log::information!("Xila: reset reason {:?}", esp_hal::system::reset_reason());
        let (controller, timeout) = watchdog;
        use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};

        static SUPERVISOR_STARTED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
        task_manager
            .spawn(task, "Watchdog", None, async move |_| {
                SUPERVISOR_STARTED.signal(());
                let Err(error) = task::watchdog::supervise(controller, timeout).await;
                log::error!("Xila: the watchdog did not start: {error}");
            })
            .await
            .expect("Failed to spawn the watchdog supervisor");
        // Both tasks run on this executor. Wait for the supervisor's first poll
        // to arm the watchdog before storage or device setup can block.
        SUPERVISOR_STARTED.wait().await;
    }
    #[cfg(any(feature = "native-dev", feature = "native-linked"))]
    {
        // SAFETY: called once at start-up before any stackful coroutine is active;
        // `Cpu::current()` returns 0 (`ProCpu`) or 1 (`AppCpu`), both `< MAX_CORES`.
        unsafe {
            stackful::set_core_id_provider(|| esp_hal::system::Cpu::current() as usize);
        }
        // SAFETY: called once at start-up before any stackful coroutine is active;
        // `heap()` is initialized before `run()`, `allocate_stack` allocates
        // exclusive `CapabilityFlags::AlwaysAccessible` internal SRAM (never PSRAM,
        // safe across flash operations and interrupts), and `deallocate_stack`
        // releases blocks back to `heap()` with the exact matching layout.
        unsafe {
            stackful::set_stack_allocator(stackful::StackAllocator::new(
                allocate_stack,
                deallocate_stack,
            ));
        }
    }
    #[cfg(feature = "native-dev")]
    native::initialize();
    if let Some(external) = memory.external {
        log::information!(
            "Xila: PSRAM {} bytes (registered: {})",
            external.size,
            external.registered
        );
        if external.size == 0 {
            log::warning!("Xila: no PSRAM detected; the heap uses internal SRAM only");
        }
    }
    if let Some(check) = memory_check {
        check(&memory);
    }
    task::yield_now().await;

    // - Subsystems.
    let users_manager: &'static users::Manager = Box::leak(Box::new(users::Manager::new()));
    // No clock survives a power cycle, and the file system needs a date: start
    // from the build date until something sets a better one. The build date is
    // its own source, so the write-back task never stores it in the RTC.
    let time_manager: &'static time::Manager<'static> =
        Box::leak(Box::new(time::Manager::unsynchronized()));
    time_manager
        .set_realtime(time::RealtimeSample {
            timestamp: build_date(),
            source: time::ClockSource::BuildDate,
            resolution: Duration::from_secs(1),
            accuracy: None,
        })
        .expect("Invalid build date");
    // Hardware clock to system, like Linux `hctosys`: when the RTC holds a valid
    // time not earlier than the build date, it seeds UTC; otherwise the
    // build-date fallback stays.
    if let Some(real_time_clock) = real_time_clock {
        match time::real_time_clock::synchronize_from_real_time_clock(
            time_manager,
            real_time_clock,
            build_date(),
        ) {
            Ok(true) => log::information!("Xila: UTC initialized from the real-time clock"),
            Ok(false) => {
                log::information!(
                    "Xila: the real-time clock holds no valid time; using the build date"
                )
            }
            Err(error) => {
                log::warning!("Xila: real-time clock read failed ({error}); using the build date")
            }
        }
    }

    // - Root file system, in internal flash.
    let flash = esp_hal::flash::Flash::new(flash, esp_hal::flash::Config::default())
        .expect("Failed to identify the flash chip");
    let drive: &'static flash::LittleFsPartition =
        Box::leak(Box::new(flash::LittleFsPartition::new(flash, storage)));
    let little_file_system_options = little_fs::Options::new(CACHE_SIZE).set_block_cycles(500);
    let (file_system, formatted) =
        drivers_shared::root_file_system::mount(drive, little_file_system_options).await;
    log::information!("Xila: LittleFS mounted");
    task::yield_now().await;
    #[cfg(feature = "long-poll-log")]
    task_manager
        .spawn(task, "Long poll log", None, async move |_| {
            drivers_shared::long_polls::log_long_polls(task_manager).await
        })
        .await
        .expect("Failed to spawn the long poll log task");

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

    let terminal_input = Box::leak(Box::new(console::standard_input()));
    #[cfg(feature = "terminal-interrupt")]
    terminal_input.enable_interrupts(&console::INTERRUPT, task_manager);
    let terminal_output = Box::leak(Box::new(console::standard_output()));
    let random_device = Box::leak(Box::new(random_device));
    mount_static!(
        virtual_file_system,
        task,
        &[
            (
                &"/devices/standard_io/output",
                CharacterDevice,
                *terminal_output
            ),
            (
                &"/devices/standard_io/error",
                CharacterDevice,
                *terminal_output
            ),
            (
                &"/devices/standard_io/null",
                CharacterDevice,
                drivers_core::NullDevice
            ),
            (&"/devices/time/clock", CharacterDevice, TimeDevice),
            (&"/devices/random/source", CharacterDevice, *random_device),
            (
                &"/devices/compute/hasher",
                CharacterDevice,
                drivers_core::HashDevice
            ),
        ]
    )
    .await
    .expect("Failed to mount the devices");
    // Only root can open the console input. A session gets it as an open file.
    virtual_file_system
        .mount_static_with_permissions(
            task,
            "/devices/standard_io/input",
            virtual_file_system::ItemStatic::CharacterDevice(terminal_input),
            xila::file_system::Permissions::USER_READ_WRITE,
        )
        .await
        .expect("Failed to mount the console input");

    #[cfg(feature = "neural-network")]
    {
        // stories260K takes 506,768 bytes (applications#512).
        #[cfg(feature = "neural-network-language-model")]
        const MAXIMUM_MODEL_SIZE: usize = 1024 * 1024;
        #[cfg(not(feature = "neural-network-language-model"))]
        const MAXIMUM_MODEL_SIZE: usize = 256 * 1024;
        virtual_file_system::hierarchy::ignore_already_exists_error(
            virtual_file_system
                .create_directory(task, &"/devices/nn")
                .await,
        )
        .expect("Failed to create neural network device directory");
        // Allocations of 4 KiB or more prefer PSRAM, including the model buffers and tensor arena.
        drivers_shared::devices::neural_network::mount_loader(
            virtual_file_system,
            task,
            "/devices/nn/cpu",
            drivers_shared::devices::neural_network::Target::Cpu,
            MAXIMUM_MODEL_SIZE,
        )
        .await
        .expect("Failed to mount CPU neural network loader");
        drivers_shared::devices::neural_network::mount_backend_information(
            virtual_file_system,
            task,
            "/devices/nn/backend",
        )
        .await
        .expect("Failed to mount neural network backend information");
    }

    drivers_peripherals::mount_peripheral(
        virtual_file_system,
        task,
        xila::lifecycle::POWER_DEVICE_PATH,
        drivers_peripherals::power::PowerHandle::new(BoardPower),
    )
    .await
    .expect("Failed to mount the power device");

    #[cfg(feature = "log-ring")]
    log_ring::mount(virtual_file_system, task)
        .await
        .expect("Failed to mount the log device");

    #[cfg(feature = "watchdog")]
    drivers_peripherals::mount_peripheral(
        virtual_file_system,
        task,
        device::watchdog::WATCHDOG_PATH,
        drivers_peripherals::watchdog::WatchdogHandle::new(),
    )
    .await
    .expect("Failed to mount the watchdog device");

    #[cfg(feature = "usb-device-status")]
    if usb_console {
        drivers_peripherals::usb_device::mount_usb_device(
            virtual_file_system,
            task,
            "usb0",
            drivers_espressif::usb_device::bus_state(),
        )
        .await
        .expect("Failed to mount the USB device status node");
    }

    // - Real-time clock: the device node, and the write-back task that stores
    // UTC in the clock when it is known to be good (system to hardware clock,
    // like Linux `systohc`). The task runs outside the clock manager, because
    // an external chip blocks on its I2C bus.
    if let Some(real_time_clock) = real_time_clock {
        drivers_peripherals::real_time_clock::mount_real_time_clock(
            virtual_file_system,
            task,
            real_time_clock,
        )
        .await
        .expect("Failed to mount the real-time clock device");
        task_manager
            .spawn(task, "Real-time clock write-back", None, async move |_| {
                time::real_time_clock::write_back_to_real_time_clock(time_manager, real_time_clock)
                    .await
            })
            .await
            .expect("Failed to spawn the real-time clock write-back task");
        log::information!("Xila: real-time clock mounted at /devices/time/real_time_clock");
    }

    // - microSD card, on boards with a slot.
    if let Some(slot) = sd_card {
        sd_card::start(slot, virtual_file_system, task, time_manager).await;
        task::yield_now().await;
    }

    #[cfg(feature = "gpio")]
    if let Some(gpio) = gpio {
        drivers_espressif::shared::mount_pin_devices(virtual_file_system, task, gpio)
            .await
            .expect("Failed to mount the GPIO devices");
    }

    #[cfg(feature = "can")]
    if let Some(controller) = can {
        let configuration = controller.configuration();
        drivers_peripherals::can::mount_can(
            virtual_file_system,
            task,
            "can0",
            controller,
            configuration,
        )
        .await
        .expect("Failed to mount the CAN device");
    }

    #[cfg(feature = "analog-input")]
    if let Some(adc) = adc {
        drivers_peripherals::adc::mount_adc(virtual_file_system, task, "main", adc)
            .await
            .expect("Failed to mount the ADC device");
    }
    #[cfg(feature = "i2s")]
    if let Some(node) = i2s {
        let name = node.name;
        let mounted = match drivers_espressif::peripherals::i2s::EspI2s::new(
            node,
            task_manager,
            task,
        )
        .await
        {
            Ok(controller) => {
                drivers_peripherals::i2s::mount_i2s(virtual_file_system, task, name, controller)
                    .await
            }
            Err(error) => Err(error),
        };
        match mounted {
            Ok(()) => log::information!("Xila: I2S mounted at /devices/i2s/{name}"),
            Err(error) => log::error!("Xila: I2S setup failed: {error:?}"),
        }
        #[cfg(feature = "i2s-board-test")]
        task_manager
            .spawn(task, "I2S board test heartbeat", None, async move |_| {
                i2s_board_test::heartbeat().await
            })
            .await
            .expect("Failed to spawn the I2S board test heartbeat");
        #[cfg(feature = "i2s-board-test")]
        task_manager
            .spawn(task, "I2S board test", None, async move |task| {
                i2s_board_test::run(virtual_file_system, task, name).await
            })
            .await
            .expect("Failed to spawn the I2S board test");
    }
    #[cfg(feature = "dac")]
    if let Some(dac) = dac {
        drivers_peripherals::dac::mount_dac(virtual_file_system, task, "main", dac)
            .await
            .expect("Failed to mount the DAC output");
    }
    #[cfg(feature = "pwm")]
    if let Some(pwm) = pwm {
        drivers_peripherals::pwm::mount_pwm(
            virtual_file_system,
            task,
            "main",
            pwm,
            peripherals::pwm::ChannelId::new(0),
        )
        .await
        .expect("Failed to mount the PWM device");
    }

    #[cfg(feature = "one_wire")]
    if let Some(bus) = one_wire {
        drivers_peripherals::one_wire::mount_one_wire(virtual_file_system, task, "one_wire0", bus)
            .await
            .expect("Failed to mount the 1-Wire bus");
    }

    // - Human interface emulation, on boards that provide a controller (the
    // composite USB device of the `usb-human-interface` feature).
    #[cfg(feature = "usb-human-interface")]
    if let Some(controller) = human_interface {
        drivers_peripherals::human_interface::mount_human_interface(
            virtual_file_system,
            task,
            "emulation",
            controller,
        )
        .await
        .expect("Failed to mount the human interface emulation device");
        log::information!("Xila: human interface emulation mounted");
    }

    // The ESP32-S3 smoke test checks that the device returns changing values.
    if check_random_device {
        let mut sample = [0u8; 8];
        File::read_slice_from_path(
            virtual_file_system,
            task,
            "/devices/random/source",
            &mut sample,
        )
        .await
        .expect("Failed to read from the random device");
        let first = u32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]);
        let second = u32::from_le_bytes([sample[4], sample[5], sample[6], sample[7]]);
        assert_ne!(first, second, "RNG returned a constant value");
        log::information!("Random generator works");
        task::yield_now().await;
    }

    // - Accounts. A file system this start just formatted is a first
    // installation: only then is the seed marker written, so that the first
    // login creates the first account.
    if formatted && has_entropy_source {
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
    let authentication_context = authentication::Context {
        virtual_file_system,
        task_manager,
        users_manager,
        task,
    };
    let accounts = if has_entropy_source {
        authentication::seed::initialize_seeded(&authentication_context).await
    } else {
        log::warning!("First account creation is disabled because no entropy source is available");
        authentication::load_all_users_and_groups(&authentication_context).await
    };
    if let Err(error) = accounts {
        log::error!("Failed to load the accounts: {error}");
    }
    #[cfg(feature = "crash")]
    if let Some(report) = pending_crash {
        match xila::crash::persistence::import(
            virtual_file_system,
            &report,
            u64::from(storage.length),
        )
        .await
        {
            // The rename into the crash directory is durable (or the crash
            // loop limit dropped the report): release the retained slot.
            Ok(_) => crash::release_retained(),
            Err(error) => {
                log::warning!("Failed to import the retained crash report: {error}")
            }
        }
    }

    // - Graphics, on boards with a screen.
    #[cfg(feature = "boot-splash")]
    let mut bootsplash = None;
    #[cfg(feature = "display")]
    let graphics_manager = if let Some(display) = display {
        let manager = graphics::start(task_manager, task, time_manager, display).await;
        #[cfg(feature = "graphical-runtime")]
        xila::graphics::appearance::restore_appearance(manager, virtual_file_system, task).await;
        #[cfg(not(feature = "graphical-runtime"))]
        graphics::show_touch_test(manager).await;
        #[cfg(feature = "boot-splash")]
        {
            bootsplash = match xila::bootsplash::Bootsplash::new(manager).await {
                Ok(bootsplash) => Some((bootsplash, time_manager.monotonic_now())),
                Err(error) => {
                    log::warning!("Xila: cannot start the bootsplash: {error:?}");
                    None
                }
            };
        }
        Some(manager)
    } else {
        None
    };
    #[cfg(not(feature = "display"))]
    if display.is_some() {
        log::warning!("Xila: the board has a screen, but the firmware has no graphics");
    }
    #[cfg(feature = "power-management")]
    power_configuration::apply(virtual_file_system, task).await;

    #[cfg(feature = "wifi")]
    let network_manager = {
        let peripherals = critical_section::with(|section| WIFI.borrow(section).take());
        match peripherals {
            Some(peripherals) => match drivers_espressif::wifi::initialize(
                peripherals,
                heap(),
                task_manager,
                virtual_file_system,
                time_manager,
                random_device,
            )
            .await
            {
                Ok(manager) => Some(manager),
                Err(error) => {
                    log::warning!("Wi-Fi: startup failed ({error})");
                    None
                }
            },
            None => None,
        }
    };

    #[cfg(feature = "wifi")]
    if let Some(manager) = network_manager {
        let http_client = Box::leak(Box::new(drivers_shared::devices::HttpClientDevice::new(
            manager,
            task_manager,
        )));
        mount_static!(
            virtual_file_system,
            task,
            &[(
                &"/devices/network/http_client",
                CharacterDevice,
                *http_client
            )]
        )
        .await
        .expect("Failed to mount HTTP client device");

        // Core mounts the raw TCP client with mode 0660 (Core decision 0399).
        #[cfg(feature = "tcp_client_device")]
        xila::network::tcp_client::TcpClientDevice::new(manager, task_manager)
            .mount(virtual_file_system, task)
            .await
            .expect("Failed to mount the TCP client device");

        #[cfg(all(xila_https_client, feature = "mqtt"))]
        let mut tls_service = None;
        // build.rs sets `xila_https_client` only with a publisher key.
        #[cfg(xila_https_client)]
        {
            match drivers_shared::devices::HttpsClientDevice::configure(
                manager,
                task_manager,
                env!("XILA_TLS_ANCHOR_PUBLIC_KEY"),
                Some(BUILD_EPOCH),
                core::num::NonZeroUsize::new(2).unwrap(),
            ) {
                Ok(device) => {
                    #[cfg(feature = "mqtt")]
                    {
                        tls_service = Some(device.service());
                    }
                    let device = Box::leak(Box::new(device));
                    mount_static!(
                        virtual_file_system,
                        task,
                        &[(&"/devices/network/https_client", CharacterDevice, *device)]
                    )
                    .await
                    .expect("Failed to mount HTTPS client device");
                }
                Err(error) => log::warning!("HTTPS: cannot configure the trust store ({error})"),
            }
        }

        #[cfg(feature = "mqtt")]
        {
            let device = xila::network::mqtt::MqttClientDevice::new(
                manager,
                task_manager,
                xila::network::mqtt::Configuration::DEFAULT,
            );
            #[cfg(xila_https_client)]
            let device = match tls_service {
                Some(service) => device.with_tls(service),
                None => device,
            };
            let device = Box::leak(Box::new(device));
            mount_static!(
                virtual_file_system,
                task,
                &[(&"/devices/network/mqtt_client", CharacterDevice, *device)]
            )
            .await
            .expect("Failed to mount the MQTT client device");
        }

        // Set UTC from the network once Wi-Fi is up. The build date stays the
        // initial value until the first successful synchronization, and is
        // also the floor: answers before it are rejected.
        if let Err(error) = xila::network::sntp::Service::new(
            task_manager,
            manager,
            time_manager,
            virtual_file_system,
            build_date(),
        )
        .start(task)
        .await
        {
            log::warning!("Xila: cannot start the SNTP service ({error:?})");
        }

        // Answer multicast DNS queries once Wi-Fi is up, so the board is
        // reachable as `<host name>.local` (platforms#382, Core decision 0349).
        #[cfg(feature = "multicast-dns")]
        if let Err(error) = xila::network::multicast_dns::Service::new(
            task_manager,
            manager,
            time_manager,
            virtual_file_system,
        )
        .start(task)
        .await
        {
            log::warning!("Xila: cannot start the multicast DNS service ({error:?})");
        }
    }

    // - Executables.
    let executable_context: &'static executable::ExecutableContext =
        Box::leak(Box::new(executable::ExecutableContext {
            #[cfg(feature = "native-dev")]
            formats: native::FORMATS,
            #[cfg(feature = "display")]
            graphics_manager,
            #[cfg(feature = "wifi")]
            network_manager,
            ..executable::ExecutableContext::new(
                task_manager,
                users_manager,
                virtual_file_system,
                time_manager,
            )
        }));
    // Mount the shells in memory. Keep the graphical shell available as a
    // fallback if the configured startup application cannot start.
    let mounted = mount_executables!(
        executable_context,
        virtual_file_system,
        task,
        &[
            (&SHELL_PATH, command_line_shell::ShellExecutable),
            #[cfg(feature = "graphical-shell")]
            (&GRAPHICAL_SHELL_PATH, graphical_shell::ShellExecutable),
        ]
    )
    .await;
    if let Err(error) = mounted {
        log::error!("Xila: cannot mount the shells: {error}");
    }
    applications::mount(
        executable_context,
        task,
        #[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
        wasm_runner,
    )
    .await;

    #[cfg(feature = "speaker")]
    match drivers_espressif::speaker::mount(speaker(), virtual_file_system, task_manager, task)
        .await
    {
        Ok(()) => log::information!("Xila: speaker mounted at /devices/audio/playback"),
        Err(error) => log::error!("Xila: speaker setup failed: {error:?}"),
    }

    task_manager
        .set_environment_variable(
            task,
            "PATH",
            "/system/executables:/applications/executables",
        )
        .expect("Failed to set the environment");
    task_manager
        .set_environment_variable(task, "Host", "xila")
        .expect("Failed to set the environment");

    // - - Time zone: the stored setting becomes `TZ` in this task and in the
    // services already started, so every task started from here inherits it.
    // A missing or invalid setting gives UTC with one warning.
    xila::local_time::initialize(task_manager, virtual_file_system, task).await;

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

    if let Some(check) = system_check {
        check();
        task::yield_now().await;
    }

    let statistics = heap().get_statistics();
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
    task::yield_now().await;

    // - Startup application: one application in place of the graphical
    // shell, when `/configuration/system/startup.json` names one. Any problem
    // is reported here, while the console still logs, and the board's usual
    // sessions start instead.
    let startup_application =
        match startup_application::load(virtual_file_system, users_manager, task).await {
            Ok(None) => None,
            Ok(Some(application)) => {
                log::information!(
                    "Xila: startup application {}",
                    startup_application::describe(&application)
                );
                let application: &'static startup_application::Application =
                    Box::leak(Box::new(application));
                Some(application)
            }
            Err(error) => {
                log::error!("Xila: startup application: {error}; starting the shell instead");
                None
            }
        };

    // - Sessions. Everything already running is a runtime service; the
    // sessions and what they launch are stopped by the lifecycle pipeline.
    let services = task_manager.get_children(task).unwrap_or_default();
    // Shutdown must stop packaged services before it commits storage. Keep
    // them out of the runtime tasks captured above (platforms#554).
    #[cfg(feature = "services")]
    let services_unstable = Some((
        time_manager.monotonic_now(),
        start_packaged_services(executable_context, task).await,
    ));
    // Let the boot report reach the console before the login prompt, unless
    // nobody reads the port yet (a USB host that has not opened it).
    for _ in 0..BOOT_REPORT_DRAIN_ATTEMPTS {
        if console::is_output_idle() {
            break;
        }
        task::Manager::sleep(BOOT_REPORT_DRAIN_INTERVAL).await;
    }
    #[cfg(feature = "boot-splash")]
    if let (Some(manager), Some((bootsplash, started))) = (graphics_manager, bootsplash) {
        // Keep the animation on screen for at least a second: only wait for
        // what the rest of the boot has not already taken.
        let shown = time_manager.monotonic_now().saturating_sub(started);
        if let Some(remaining) = BOOTSPLASH_MINIMUM_DURATION.checked_sub(shown) {
            task::Manager::sleep(remaining).await;
        }
        if let Err(error) = bootsplash.stop(manager).await {
            log::warning!("Xila: cannot stop the bootsplash: {error:?}");
        }
    }
    // From now on a person may be typing on the console: keep the log quiet.
    console::set_interactive(true);
    match startup_application {
        None => {
            for session in sessions {
                session::spawn(task_manager, task, executable_context, session).await;
            }
        }
        Some(application) => {
            let plan = startup_application::plan(sessions, session::Session::is_graphical);
            for session in plan.kept {
                session::spawn(task_manager, task, executable_context, session).await;
            }
            session::spawn_application(
                task_manager,
                task,
                executable_context,
                application,
                plan.replaced,
            )
            .await;
        }
    }
    System {
        time_manager,
        virtual_file_system,
        #[cfg(feature = "services")]
        executable_context,
        services,
        #[cfg(feature = "services")]
        services_unstable,
    }
}
