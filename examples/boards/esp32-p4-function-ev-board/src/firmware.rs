//! Espressif's ESP32-P4X-Function-EV-Board: chip revision v3.0 or later,
//! 16 MB of flash, 32 MB of PSRAM and the console on UART0.
extern crate alloc;

use core::panic::PanicInfo;

use alloc::boxed::Box;
#[cfg(feature = "analog-input")]
use drivers_espressif::peripherals::adc::EspAdc;
use drivers_espressif::random::RandomDevice;
use esp_hal::{
    psram::{Psram, PsramConfig},
    timer::systimer::SystemTimer,
    uart::{Config as UartConfiguration, Uart},
};
use esp_storage::FlashStorage;
use firmware::{Board, ExternalMemory, MemoryReport, StoragePartition, parse_decimal, session};

esp_bootloader_esp_idf::esp_app_desc!();

/// The `storage` partition of `partitions.csv`.
const STORAGE: StoragePartition = StoragePartition {
    offset: parse_decimal(env!("XILA_STORAGE_OFFSET")) as u32,
    length: parse_decimal(env!("XILA_STORAGE_LENGTH")) as u32,
};

#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    let heap = firmware::initialize_heap();

    let psram = Psram::new(peripherals.PSRAM, PsramConfig::default());
    let (start, size) = psram.raw_parts();
    // SAFETY: The detected PSRAM is reserved exclusively for this allocator.
    let registered = unsafe { heap.init_psram_from_hal(&psram) };

    let system_timer = SystemTimer::new(peripherals.SYSTIMER);
    drivers_espressif::time::initialize(system_timer.alarm0);

    let serial = Uart::new(peripherals.UART0, UartConfiguration::default())
        .expect("Failed to configure UART0")
        .with_tx(peripherals.GPIO37)
        .with_rx(peripherals.GPIO38);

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

    firmware::run(Board {
        name: "ESP32-P4X-Function-EV-Board",
        console: serial.into(),
        flash_storage: FlashStorage::new(peripherals.FLASH),
        storage: STORAGE,
        #[cfg(not(feature = "analog-input"))]
        random_device: RandomDevice::new(peripherals.RNG, peripherals.ADC1),
        #[cfg(feature = "analog-input")]
        random_device: RandomDevice::from_entropy_source(|_| {
            Err(xila::io_error::Kind::DeviceUnavailable)
        }),
        has_entropy_source: !cfg!(feature = "analog-input"),
        check_random_device: false,
        memory: MemoryReport {
            internal_sram_size: 768 * 1024,
            external: Some(ExternalMemory {
                start: start as usize,
                size,
                registered,
            }),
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
                    2 * 1024 * 1024,
                    4 * 1024 * 1024,
                    256 * 1024,
                    16384,
                )
            } else {
                firmware::WasmRunner::INTERNAL_LIMITS
            }),
        ),
        memory_check: None,
        system_check: None,
        display: None,
        sd_card: None,
        gpio: None,
        // J1 header pins used by this board: GPIO20 (pin 13, ADC1), GPIO21
        // (pin 11, CAN transmit), GPIO22 (pin 12, CAN receive), and GPIO37 and
        // GPIO38 (pins 8 and 10, UART0 console).
        #[cfg(feature = "can")]
        can: Some(firmware::can_controller(
            peripherals.TWAI0,
            peripherals.GPIO22,
            peripherals.GPIO21,
            cfg!(feature = "can-loopback"),
        )),
        #[cfg(feature = "analog-input")]
        adc: Some(
            EspAdc::new(peripherals.ADC1, peripherals.GPIO20, 110)
                .expect("Failed to configure the ADC input"),
        ),
        real_time_clock: Some(real_time_clock),
        #[cfg(feature = "watchdog")]
        watchdog: (
            drivers_espressif::watchdog::TimerGroupWatchdog::new(peripherals.TIMG1),
            // Allow for flash operations on the 16 MiB board with no radio startup.
            core::time::Duration::from_secs(30),
        ),
        sessions: &[session::CONSOLE],
    })
}

#[panic_handler]
fn panic(information: &PanicInfo<'_>) -> ! {
    esp_println::println!("Xila panic: {information}");
    loop {
        core::hint::spin_loop();
    }
}
