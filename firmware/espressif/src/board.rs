//! The board description that a board crate hands to [`crate::run`].

#[cfg(feature = "speaker")]
use alloc::boxed::Box;
#[cfg(feature = "analog-input")]
use drivers_espressif::peripherals::adc::EspAdc;
#[cfg(feature = "dac")]
use drivers_espressif::peripherals::dac::EspDac;
#[cfg(feature = "pwm")]
use drivers_espressif::peripherals::pwm::EspPwm;
#[cfg(feature = "gpio")]
use drivers_espressif::shared::Gpio;
use drivers_espressif::{console::ConsolePort, random::RandomDevice};
use peripherals::real_time_clock::RealTimeClockController;
use xila::file_system::DirectCharacterDevice;

use crate::{SdCardSlot, session::Session};

/// Everything the firmware needs to know about a board. The board crate
/// initializes the peripherals and moves them in here.
pub struct Board {
    /// The board's name, logged at boot.
    pub name: &'static str,
    /// Report copied from retention before other devices start.
    #[cfg(feature = "crash")]
    pub pending_crash: Option<alloc::boxed::Box<[u8]>>,
    /// The console: a UART or the USB Serial/JTAG controller.
    pub console: ConsolePort,
    /// The flash chip that holds the storage partition.
    pub flash: esp_hal::peripherals::FLASH<'static>,
    /// The LittleFS partition, from the board's partition table.
    pub storage: StoragePartition,
    /// `/devices/random/source`.
    pub random_device: RandomDevice,
    /// Whether `random_device` is a secure entropy source. Without one, the
    /// firmware does not offer the creation of the first account.
    pub has_entropy_source: bool,
    /// Whether to check at boot that the random device returns changing values.
    pub check_random_device: bool,
    /// The memory the board gave the heap, for the boot report.
    pub memory: MemoryReport,
    /// The WebAssembly runner with this board's limits.
    #[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
    pub wasm_runner: WasmRunner,
    /// A board check that runs after the memory report, for example a PSRAM
    /// or executable memory self-test.
    pub memory_check: Option<fn(&MemoryReport)>,
    /// A board check that runs once the executables are mounted, before the
    /// heap report, for example a test frame on an emulated display.
    pub system_check: Option<fn()>,
    /// The microSD slot, on boards that have one. The firmware probes it once,
    /// at boot, and mounts a card that holds LittleFS.
    pub sd_card: Option<SdCardSlot>,
    /// Opens the I2S transmitter on the executor that runs the speaker task.
    #[cfg(feature = "speaker")]
    pub speaker: Box<dyn FnOnce() -> drivers_espressif::speaker::Transmitter + Send>,
    /// The I2S transmitter mounted at `/devices/i2s/<name>`. `None` mounts no
    /// I2S device.
    #[cfg(feature = "i2s")]
    pub i2s: Option<drivers_espressif::peripherals::i2s::Node>,
    /// The screen, on boards that have one. The firmware drives it when it is
    /// built with the `display` feature.
    pub display: Option<Display>,
    /// The GPIO controller, mounted at `/devices/gpio/pin<number>` for each
    /// line it exposes. The board decides which lines it exposes: it withholds
    /// every pin that its own drivers use. `None` mounts no GPIO device.
    #[cfg(feature = "gpio")]
    pub gpio: Option<&'static Gpio>,
    /// The CAN controller mounted at `/devices/can/can0`.
    #[cfg(feature = "can")]
    pub can: Option<drivers_espressif::peripherals::can::EspCan>,
    /// Optional SAR ADC endpoint, mounted at `/devices/adc/main`.
    #[cfg(feature = "analog-input")]
    pub adc: Option<EspAdc>,
    /// Optional DAC endpoint, mounted at `/devices/dac/main`.
    #[cfg(feature = "dac")]
    pub dac: Option<EspDac>,
    #[cfg(feature = "pwm")]
    /// Optional LEDC endpoint, mounted at `/devices/pwm/main`.
    pub pwm: Option<&'static EspPwm>,
    /// The standard-speed bus mounted at `/devices/one_wire/one_wire0`.
    #[cfg(feature = "one_wire")]
    pub one_wire: Option<drivers_espressif::peripherals::one_wire::RmtBus<'static>>,
    /// The real-time clock, mounted at `/devices/time/real_time_clock` through
    /// the upper half and used to seed UTC at start-up and to write UTC back.
    /// On the ESP32 family this is the internal RTC
    /// ([`internal_real_time_clock`](crate::internal_real_time_clock)); a board
    /// with an external chip on an I2C bus passes
    /// `drivers_peripherals::real_time_clock::ExternalRealTimeClock` instead.
    /// `None` mounts no RTC device and keeps the build-date fallback.
    pub real_time_clock: Option<&'static dyn RealTimeClockController>,
    /// The USB human interface emulation controller, mounted at
    /// `/devices/human_interface/emulation` through the upper half
    /// (`usb-human-interface` feature). `None` mounts no such device.
    #[cfg(feature = "usb-human-interface")]
    pub human_interface: Option<drivers_espressif::human_interface::UsbHumanInterfaceController>,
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
pub struct WasmRunner(xila::virtual_file_system::ItemStatic);

#[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
impl WasmRunner {
    /// Limits for boards with only internal SRAM.
    pub const INTERNAL_LIMITS: wasm::LaunchOptions =
        wasm::LaunchOptions::with_limits(64 * 1024, 96 * 1024, 16 * 1024, 1024);

    /// The runner of the engine of this build, with the limits of the board.
    pub fn new(limits: wasm::LaunchOptions) -> Self {
        let runner = wasm::WasmExecutable::new(Engine::DEFAULT).with_options(limits);
        Self(xila::virtual_file_system::ItemStatic::CharacterDevice(
            alloc::boxed::Box::leak(alloc::boxed::Box::new(runner)),
        ))
    }

    pub(crate) fn device(self) -> xila::virtual_file_system::ItemStatic {
        self.0
    }
}

/// Constructs a board CAN controller at 500 kbit/s.
#[cfg(feature = "can")]
pub fn can_controller(
    peripheral: esp_hal::peripherals::TWAI0<'static>,
    receive: impl esp_hal::gpio::interconnect::PeripheralInput<'static>,
    transmit: impl esp_hal::gpio::interconnect::PeripheralOutput<'static>,
    loopback: bool,
) -> drivers_espressif::peripherals::can::EspCan {
    use peripherals::can::{BusConfiguration, Mode};

    let mode = if loopback {
        Mode::Loopback
    } else {
        Mode::Normal
    };
    let configuration = BusConfiguration {
        nominal_bit_rate: 500_000,
        data_bit_rate: None,
        mode,
    };
    drivers_espressif::peripherals::can::EspCan::new(peripheral, receive, transmit, configuration)
        .expect("Failed to configure CAN")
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
