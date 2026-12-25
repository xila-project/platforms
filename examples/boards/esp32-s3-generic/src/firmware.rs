//! ESP32-S3 firmware for development boards with a serial console only.
//!
//! The firmware uses no board wiring except the serial console. It runs on the
//! ESP32-S3-DevKitC-1 and on boards with the same module and a USB-to-UART
//! bridge on UART0. The opt-in `psram` feature adds the PSRAM of the module to
//! the heap when esp-hal detects it at run time.

extern crate alloc;
use alloc::boxed::Box;

#[cfg(feature = "gpio")]
mod gpio;

use core::panic::PanicInfo;

use drivers_espressif::random::RandomDevice;
use esp_hal::{
    clock::CpuClock,
    timer::systimer::SystemTimer,
    uart::{Config as UartConfiguration, Uart},
};
use firmware::{Board, ExternalMemory, MemoryReport, StoragePartition, parse_decimal, session};

esp_bootloader_esp_idf::esp_app_desc!();

/// The `storage` partition of `layout.toml`.
const STORAGE: StoragePartition = StoragePartition {
    offset: parse_decimal(env!("XILA_STORAGE_OFFSET")) as u32,
    length: parse_decimal(env!("XILA_STORAGE_LENGTH")) as u32,
};

/// esp-hal starts the ESP32-S3 at 80 MHz by default; 240 MHz is the chip's
/// maximum and the usual setting of ESP-IDF. The UART takes its clock from the
/// crystal or the 80 MHz APB clock, so its rate does not change.
const CPU_CLOCK: CpuClock = CpuClock::_240MHz;

#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CPU_CLOCK));
    #[cfg_attr(not(feature = "psram"), allow(unused_variables))]
    let heap = firmware::initialize_heap();

    // The PSRAM of the module: quad or octal, and its size, come from esp-hal
    // at run time. A module without PSRAM gives a size of zero. The memory
    // runs at 40 MHz, like the flash that the bootloader header sets, so that
    // no module needs a timing calibration.
    #[cfg(feature = "psram")]
    let external = {
        use esp_hal::psram::{FlashFreq, Psram, PsramConfig, SpiRamFreq};

        let psram = Psram::new(
            peripherals.PSRAM,
            PsramConfig {
                ram_frequency: SpiRamFreq::Freq40m,
                flash_frequency: FlashFreq::FlashFreq40m,
                ..PsramConfig::default()
            },
        );
        let (start, size) = psram.raw_parts();
        // SAFETY: the heap is the only owner of this PSRAM mapping.
        let registered = unsafe { heap.init_psram_from_hal(&psram) };
        Some(ExternalMemory {
            start: start as usize,
            size,
            registered,
        })
    };
    #[cfg(not(feature = "psram"))]
    let external: Option<ExternalMemory> = None;
    let registered = external.is_some_and(|memory| memory.registered);

    let system_timer = SystemTimer::new(peripherals.SYSTIMER);
    drivers_espressif::time::initialize(system_timer.alarm0);

    // The UART port of the development boards goes through a USB-to-UART
    // bridge on UART0: TX GPIO43, RX GPIO44.
    let serial = Uart::new(peripherals.UART0, UartConfiguration::default())
        .expect("Failed to configure UART0")
        .with_tx(peripherals.GPIO43)
        .with_rx(peripherals.GPIO44);

    let real_time_clock = Box::leak(Box::new(
        drivers_espressif::real_time_clock::InternalRealTimeClock::new(
            esp_hal::rtc_cntl::Rtc::new(peripherals.RTC_TIMER),
            i64::try_from(firmware::BUILD_EPOCH)
                .expect("the build date fits in a signed timestamp"),
        ),
    ));
    #[cfg(feature = "log-ring")]
    {
        static LOG_RING: firmware::log_ring::RingBuffer<4096> =
            firmware::log_ring::RingBuffer::new();
        firmware::log_ring::install(&LOG_RING);
    }

    #[cfg(feature = "one_wire")]
    let one_wire = {
        use drivers_espressif::peripherals::one_wire::RmtBus;
        use esp_hal::{
            Blocking,
            rmt::{Rmt, RmtConfig},
        };
        use static_cell::StaticCell;

        static RMT: StaticCell<Rmt<'static, Blocking>> = StaticCell::new();
        let rmt = RMT.init(
            Rmt::new(peripherals.RMT, RmtConfig::default()).expect("Failed to initialize RMT"),
        );
        RmtBus::new(
            rmt,
            peripherals.RMT_CH0,
            peripherals.RMT_CH4,
            peripherals.GPIO7,
        )
        .expect("Failed to configure the 1-Wire bus")
    };

    let board = Board {
        name: "ESP32-S3 (generic development board)",
        console: serial.into(),
        flash: peripherals.FLASH,
        storage: STORAGE,
        random_device: RandomDevice::new(peripherals.RNG, peripherals.ADC1),
        has_entropy_source: true,
        check_random_device: true,
        memory: MemoryReport {
            internal_sram_size: 512 * 1024,
            external,
        },
        #[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
        wasm_runner: firmware::WasmRunner::new(
            firmware::wasm::WasmExecutable::new({
                #[cfg(feature = "wasm-engine-wamr")]
                let engine = firmware::wasm::WamrEngine::DEFAULT;
                #[cfg(not(feature = "wasm-engine-wamr"))]
                let engine = firmware::wasm::WasmiEngine::DEFAULT;
                engine
            })
            .with_options(if registered {
                firmware::wasm::LaunchOptions::with_limits(
                    512 * 1024,
                    1280 * 1024,
                    128 * 1024,
                    4096,
                )
            } else {
                firmware::WasmRunner::INTERNAL_LIMITS
            }),
        ),
        memory_check: if cfg!(feature = "psram") {
            Some(check_memory)
        } else {
            None
        },
        system_check: None,
        display: None,
        sd_card: None,
        #[cfg(feature = "gpio")]
        gpio: Some(gpio::controller()),
        #[cfg(feature = "one_wire")]
        one_wire: Some(one_wire),
        real_time_clock: Some(real_time_clock),
        #[cfg(feature = "watchdog")]
        watchdog: (
            drivers_espressif::watchdog::TimerGroupWatchdog::new(peripherals.TIMG1),
            // Allow time for Wi-Fi startup as well as a fresh LittleFS format.
            core::time::Duration::from_secs(60),
        ),
        sessions: &[session::CONSOLE],
    };
    #[cfg(feature = "wifi")]
    firmware::run_with_wifi(
        board,
        drivers_espressif::wifi::Hardware::Station(drivers_espressif::wifi::Peripherals {
            radio: peripherals.WIFI,
            scheduler_timer: peripherals.TIMG0,
        }),
    );
    #[cfg(not(feature = "wifi"))]
    firmware::run(board)
}

/// The board's memory check: the PSRAM self-test. It does nothing without PSRAM.
fn check_memory(report: &MemoryReport) {
    firmware::psram_self_test::run(firmware::heap(), report);
}

#[panic_handler]
fn panic(information: &PanicInfo<'_>) -> ! {
    firmware::panic::restart(|| esp_println::println!("Xila panic: {information}"))
}
