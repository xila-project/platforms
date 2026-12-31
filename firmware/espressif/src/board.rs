//! The description of a board, and its declaration as a [`System`].

use alloc::{boxed::Box, vec::Vec};

use drivers_espressif::{console::ConsolePort, random::RandomDevice};
use peripherals::real_time_clock::RealTimeClockController;
use xila::file_system::DirectCharacterDevice;

#[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
use system::Program;
use system::{Device, Session, Step, System};

use crate::{Chip, parts};

/// Everything the firmware needs to know about a board. The board crate
/// initializes the peripherals and moves them in here.
pub struct Board {
    /// The board's name, logged at boot.
    pub name: &'static str,
    /// Report copied from retention before other devices start.
    #[cfg(feature = "crash")]
    pub pending_crash: Option<Box<[u8]>>,
    /// The console: a UART or the USB Serial/JTAG controller.
    pub console: ConsolePort,
    /// The flash chip that holds the storage partition.
    pub flash: esp_hal::peripherals::FLASH<'static>,
    /// The LittleFS partition, from the board's partition table.
    pub storage: StoragePartition,
    /// `/devices/random/source`.
    pub random_device: RandomDevice,
    /// The memory the board gave the heap, for the boot report.
    pub memory: MemoryReport,
    /// The WebAssembly runner with this board's limits.
    #[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
    pub wasm_runner: WasmRunner,
    /// A board check that runs after the memory report, for example a PSRAM
    /// or executable memory self-test.
    pub memory_check: Option<fn(&MemoryReport)>,
    /// The screen, if it answers.
    #[cfg(feature = "display")]
    pub display: Option<Display>,
    /// The real-time clock, mounted at `/devices/time/real_time_clock`, used to seed UTC
    /// at start-up and to write UTC back. This is the internal clock of the chip
    /// ([`internal_real_time_clock`](crate::internal_real_time_clock)), or
    /// `drivers_peripherals::real_time_clock::ExternalRealTimeClock` for an external
    /// chip on an I2C bus.
    pub real_time_clock: &'static dyn RealTimeClockController,
    /// The devices of the pins of the board, such as [`can`](crate::can).
    pub devices: Vec<Device>,
    /// The other parts of the board, such as [`pins`](crate::pins), and its checks.
    pub steps: Vec<Step>,
    /// The operating system watchdog and its timeout (`watchdog` feature).
    #[cfg(feature = "watchdog")]
    pub watchdog: (
        drivers_espressif::watchdog::TimerGroupWatchdog,
        core::time::Duration,
    ),
    /// The sessions to start, each on its own terminal.
    pub sessions: &'static [Session],
}

/// The engine of a build: WAMR when the build has it, else Wasmi.
#[cfg(feature = "wasm-engine-wamr")]
type Engine = wasm::WamrEngine;
#[cfg(all(feature = "wasm-engine-wasmi", not(feature = "wasm-engine-wamr")))]
type Engine = wasm::WasmiEngine;

/// The executable device selected by a board for WebAssembly guests.
#[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
pub struct WasmRunner(&'static dyn xila::file_system::CharacterDevice);

#[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
impl WasmRunner {
    /// Limits for boards with only internal SRAM.
    pub const INTERNAL_LIMITS: wasm::LaunchOptions =
        wasm::LaunchOptions::with_limits(64 * 1024, 96 * 1024, 16 * 1024, 1024);

    /// The runner of the engine of this build, with the limits of the board.
    pub fn new(limits: wasm::LaunchOptions) -> Self {
        let runner = wasm::WasmExecutable::new(Engine::DEFAULT).with_options(limits);
        Self(Box::leak(Box::new(runner)))
    }

    pub fn program(self) -> Program {
        Program::device("/applications/executables/wasm", self.0)
    }
}

/// Asynchronous flush hooks for a screen whose bus can stream one LVGL draw
/// buffer over DMA while LVGL renders into the second draw buffer.
#[cfg(feature = "display")]
pub trait AsynchronousFlush: Send + Sync {
    /// Starts flushing `data` (already in the panel's wire pixel format) to
    /// `area`. Returns `true` when a transfer started, which
    /// [`wait_for_flush`](Self::wait_for_flush) must complete before `data` is
    /// reused, or `false` when the screen reads `data` no more.
    ///
    /// # Safety
    ///
    /// When this returns `true`, the memory behind `data` must stay valid and
    /// unmodified until [`wait_for_flush`](Self::wait_for_flush) returns.
    unsafe fn start_flush(&self, area: device::screen::Area, data: &[u8]) -> bool;

    /// Waits for any in-flight flush started by [`start_flush`](Self::start_flush)
    /// to complete.
    fn wait_for_flush(&self);
}

/// A screen for Xila's graphics, with its optional pointer.
pub struct Display {
    /// The screen device: resolution, drawing area and pixel writes.
    pub screen: &'static dyn DirectCharacterDevice,
    /// A pointer, such as a touch panel, that LVGL polls.
    pub pointer: Option<&'static dyn DirectCharacterDevice>,
    /// Size of each LVGL draw buffer in pixels: LVGL renders in partial mode,
    /// one area of at most this many pixels per flush.
    pub draw_buffer_pixels: usize,
    /// Whether LVGL renders into one buffer while the other is flushed.
    pub double_buffered: bool,
    /// Whether the screen takes RGB565 with the high byte first, as 8-bit
    /// 8080 and SPI panels do: LVGL then renders in that byte order.
    pub byte_swapped_rgb565: bool,
    /// Whether to keep the draw buffers in internal SRAM, where DMA reads them
    /// without cache maintenance and fast enough for the panel bus.
    pub internal_draw_buffers: bool,
    /// Optional asynchronous flush driver. When present, LVGL starts flushes
    /// here and waits in its `flush_wait_cb` so rendering overlaps DMA.
    #[cfg(feature = "display")]
    pub asynchronous_flush: Option<&'static dyn AsynchronousFlush>,
    /// Optional LVGL display refresh and pointer polling period in
    /// milliseconds. When `None`, LVGL keeps `LV_DEF_REFR_PERIOD` (33 ms).
    pub refresh_period_milliseconds: Option<u32>,
    /// Round invalidated areas to an even width so RGB565 writes are always
    /// 4-byte multiples, keeping ESP32 SPI DMA on its zero-copy path.
    pub align_area_width_even: bool,
    /// Whether the theme renders in its light mode, for a screen that takes
    /// too long to redraw to follow animations: state changes and animated
    /// scrolls then take one frame, and modal backdrops are not blended.
    pub light_rendering: bool,
}

/// The memory the board gave the heap.
#[derive(Clone, Copy, Debug)]
pub struct MemoryReport {
    /// The chip's internal SRAM, of which [`crate::HEAP_SIZE`] is reserved for
    /// the heap; the rest holds the stacks, static data and code that runs from
    /// RAM.
    pub internal_sram_size: usize,
    /// The external PSRAM, on boards that set it up, even when none was found.
    pub external: Option<ExternalMemory>,
}

/// External PSRAM as esp-hal mapped it.
#[derive(Clone, Copy, Debug)]
pub struct ExternalMemory {
    /// Start address of the mapping.
    pub start: usize,
    /// Size of the mapping in bytes; zero when no PSRAM was found.
    pub size: usize,
    /// Whether the heap uses it.
    pub registered: bool,
}

/// A data partition in the flash, in bytes.
#[derive(Clone, Copy, Debug)]
pub struct StoragePartition {
    pub offset: u32,
    pub length: u32,
}

/// The `storage` partition of the board crate that calls it, from the values that
/// its build script reads from `layout.toml`, or from `partitions.csv` on a board
/// without a layout (`examples/boards/build_support.rs`).
#[macro_export]
macro_rules! storage_partition {
    () => {
        const {
            $crate::StoragePartition {
                offset: $crate::parse_decimal(env!("XILA_STORAGE_OFFSET")) as u32,
                length: $crate::parse_decimal(env!("XILA_STORAGE_LENGTH")) as u32,
            }
        }
    };
}

/// Parses a decimal number at compile time, for the values that build scripts
/// pass through the environment. Fails the build on anything else.
pub const fn parse_decimal(text: &str) -> u64 {
    let digits = text.as_bytes();
    assert!(!digits.is_empty(), "expected a decimal number");
    let mut value: u64 = 0;
    let mut index = 0;
    while index < digits.len() {
        let digit = digits[index];
        assert!(digit.is_ascii_digit(), "expected a decimal number");
        value = value * 10 + (digit - b'0') as u64;
        index += 1;
    }
    value
}

/// Starts Xila on `board`. Call it from the board's entry point, after
/// [`crate::initialize_heap`] and the time driver.
pub fn run(board: Board) -> ! {
    let (chip, system, _) = declare(board);
    crate::start(chip, system)
}

/// Starts Xila on `board` with a radio.
#[cfg(feature = "wifi")]
pub fn run_with_wifi(board: Board, radio: drivers_espressif::wifi::Hardware) -> ! {
    let (chip, system, random) = declare(board);
    let system = system
        .network(move |start| parts::wifi(start, radio, random))
        .network_clients(parts::network_clients());
    crate::start(chip, system)
}

/// [`run_with_wifi`] on a board with the radio of the chip. The radio scheduler
/// takes timer group 0, so the board must not use it for something else.
#[cfg(feature = "wifi")]
pub fn run_with_station(
    board: Board,
    radio: esp_hal::peripherals::WIFI<'static>,
    scheduler_timer: esp_hal::peripherals::TIMG0<'static>,
) -> ! {
    use drivers_espressif::wifi::{Hardware, Peripherals};

    let station = Peripherals {
        radio,
        scheduler_timer,
    };
    run_with_wifi(board, Hardware::Station(station))
}

/// Declares what `board` has.
fn declare(board: Board) -> (Chip, System, &'static RandomDevice) {
    let random: &'static RandomDevice = Box::leak(Box::new(board.random_device));
    let (memory, clock) = (board.memory, board.real_time_clock);

    let system = System::new(
        board.name,
        parts::base(board.flash, board.storage, random, clock),
    )
    .devices(parts::devices(clock))
    .devices(board.devices)
    .accounts()
    .executable_formats(parts::EXECUTABLE_FORMATS)
    .programs(parts::programs(&memory))
    .programs([
        #[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
        board.wasm_runner.program(),
    ])
    .search_path(parts::SEARCH_PATH)
    .time_zone()
    .services(parts::services())
    .steps(board.steps)
    .steps(parts::steps(memory, clock))
    .steps([
        #[cfg(feature = "crash")]
        parts::crash_report(board.pending_crash, board.storage),
    ])
    .startup_file()
    .sessions(board.sessions.iter().copied());

    #[cfg(feature = "graphical-runtime")]
    let system = system.graphics(|start| crate::graphics::start(start, board.display));
    #[cfg(all(feature = "display", not(feature = "graphical-runtime")))]
    let system = system.steps([Step::new(
        system::Stage::Graphics,
        "touch test",
        async |start| {
            if let Some(manager) = crate::graphics::start(start, board.display).await {
                crate::graphics::show_touch_test(manager).await;
            }
        },
    )]);

    let chip = Chip {
        console: board.console,
        memory,
        memory_check: board.memory_check,
        #[cfg(feature = "watchdog")]
        watchdog: board.watchdog,
    };
    (chip, system, random)
}
