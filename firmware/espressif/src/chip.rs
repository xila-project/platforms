//! The start of the chip, before the system: the console, the watchdog and the
//! memory report.

use alloc::boxed::Box;
use core::time::Duration;

use drivers_espressif::{
    console::{self, ConsolePort},
    executor::Executor,
};
use system::{System, boxed, spawn};
use xila::{log, task};

use crate::{MemoryReport, TASK_MANAGER};

/// What a board gives to the start of the chip.
pub struct Chip {
    pub console: ConsolePort,
    pub memory: MemoryReport,
    /// Runs before the subsystems, for example [`crate::psram_self_test::run`].
    pub memory_check: Option<fn(&MemoryReport)>,
    /// The watchdog, and the longest time without a pass of the executor.
    #[cfg(feature = "watchdog")]
    pub watchdog: (drivers_espressif::watchdog::TimerGroupWatchdog, Duration),
}

/// Starts `chip`, then `system`. Call it from the entry point of the board, after
/// [`crate::initialize_heap`] and the time driver.
pub fn start(chip: Chip, system: System) -> ! {
    let parts = Box::new((chip, system));
    Executor::take().start(move |spawner| {
        let identifier = TASK_MANAGER
            .register_spawner(spawner)
            .expect("Failed to register the executor");
        TASK_MANAGER
            .spawn_on(
                spawner,
                task::Manager::ROOT_TASK_IDENTIFIER,
                "start",
                Some(identifier),
                move |task| run(task, parts),
            )
            .expect("Failed to spawn the start task");
    })
}

async fn run(task: task::TaskIdentifier, parts: Box<(Chip, System)>) {
    // This task never ends, and a future keeps the size of its largest state. Each
    // large state has its own heap block, which is free again while the sessions run.
    let running = {
        let (chip, system) = *parts;
        let name = system.name();
        boxed(|| start_chip(chip, task, name)).await;
        boxed(|| system.start(&TASK_MANAGER)).await
    };
    #[cfg(feature = "crash")]
    let mut stable = false;
    running
        .wait(|| {
            #[cfg(feature = "crash")]
            if !stable {
                stable = crate::crash::mark_stable();
            }
        })
        .await;
    console::set_interactive(false);
    if let Err(error) = running.shut_down(Duration::from_secs(5)).await {
        log::error!("Shutdown failed: {error}; resources are retained");
    }
}

async fn start_chip(chip: Chip, task: task::TaskIdentifier, name: &str) {
    let task_manager = &TASK_MANAGER;
    log::initialize(&console::LOGGER).expect("Failed to initialize logger");
    let console_runner = console::ConsoleRunner::new(chip.console);
    spawn(task_manager, task, "Serial console", |_| async {
        console_runner.run().await;
    })
    .await
    .expect("Failed to spawn the serial console");

    log::information!("Xila ESP32 startup");
    log::information!("Xila: board {name}");
    #[cfg(feature = "watchdog")]
    {
        use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};

        log::information!("Xila: reset reason {:?}", esp_hal::system::reset_reason());
        let (controller, timeout) = chip.watchdog;
        static SUPERVISOR_STARTED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
        spawn(task_manager, task, "Watchdog", async move |_| {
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
    #[cfg(feature = "stackful")]
    {
        // SAFETY: called once at start-up before any stackful coroutine is active;
        // `Cpu::current()` returns 0 (`ProCpu`) or 1 (`AppCpu`), both `< MAX_CORES`.
        unsafe {
            stackful::set_core_id_provider(|| esp_hal::system::Cpu::current() as usize);
        }
        // SAFETY: called once at start-up before any stackful coroutine is active;
        // `heap()` is initialized before `start()`, `allocate_stack` allocates
        // exclusive `CapabilityFlags::AlwaysAccessible` internal SRAM (never PSRAM,
        // safe across flash operations and interrupts), and `deallocate_stack`
        // releases blocks back to `heap()` with the exact matching layout.
        unsafe {
            stackful::set_stack_allocator(stackful::StackAllocator::new(
                crate::allocate_stack,
                crate::deallocate_stack,
            ));
        }
    }
    #[cfg(feature = "native-dev")]
    crate::native::initialize();
    if let Some(external) = chip.memory.external {
        log::information!(
            "Xila: PSRAM {} bytes (registered: {})",
            external.size,
            external.registered
        );
        if external.size == 0 {
            log::warning!("Xila: no PSRAM detected; the heap uses internal SRAM only");
        }
    }
    if let Some(check) = chip.memory_check {
        check(&chip.memory);
    }
    task::yield_now().await;
}
