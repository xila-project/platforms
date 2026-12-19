//! Espressif QEMU's ESP32-S3 machine: 16 MiB of flash, the console on UART0 and
//! the emulator's virtual RGB panel, which renders one test frame at boot.
//!
//! The board uses the flash layout and the bootloader of the WT32-SC01 Plus
//! (decision 0073), so the emulator tests the firmware update of that board.

extern crate alloc;
use alloc::boxed::Box;

use core::panic::PanicInfo;

use drivers_espressif::random::RandomDevice;
use esp_hal::{
    timer::systimer::SystemTimer,
    uart::{Config as UartConfiguration, Uart},
};
use firmware::{Board, MemoryReport, StoragePartition, parse_decimal, session};

mod display;

esp_bootloader_esp_idf::esp_app_desc!();

#[cfg(feature = "crash")]
fn crash_metadata() -> firmware::crash::Metadata {
    firmware::crash::Metadata {
        target: "esp32-s3-qemu",
        firmware_version: env!("CARGO_PKG_VERSION"),
        image_identifier: ESP_APP_DESC.app_elf_sha256(),
    }
}

/// The `storage` partition of `layout.toml`.
const STORAGE: StoragePartition = StoragePartition {
    offset: parse_decimal(env!("XILA_STORAGE_OFFSET")) as u32,
    length: parse_decimal(env!("XILA_STORAGE_LENGTH")) as u32,
};

#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    firmware::initialize_heap();
    #[cfg(feature = "crash")]
    let pending_crash = firmware::crash::early_boot(crash_metadata());

    let system_timer = SystemTimer::new(peripherals.SYSTIMER);
    drivers_espressif::time::initialize(system_timer.alarm0);
    #[cfg(feature = "crash-smoke-test")]
    if matches!(
        esp_hal::system::reset_reason(),
        Some(esp_hal::rtc_cntl::SocResetReason::ChipPowerOn)
    ) {
        panic!("Crash report smoke test");
    }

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

    let board = Board {
        #[cfg(feature = "crash")]
        pending_crash,
        name: "ESP32-S3 (Espressif QEMU)",
        #[cfg(feature = "firmware-update")]
        identifier: "esp32-s3-qemu",
        console: serial.into(),
        flash: peripherals.FLASH,
        storage: STORAGE,
        random_device: RandomDevice::new(peripherals.RNG, peripherals.ADC1),
        has_entropy_source: true,
        // The smoke test checks that the device returns changing values.
        check_random_device: true,
        memory: MemoryReport {
            internal_sram_size: 512 * 1024,
            external: None,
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
            .with_options(firmware::wasm::LaunchOptions::with_limits(
                64 * 1024,
                128 * 1024,
                64 * 1024,
                1024,
            )),
        ),
        memory_check: Some(firmware::native::log_self_test),
        system_check: Some(display::render),
        display: None,
        sd_card: None,
        gpio: None,
        real_time_clock: Some(real_time_clock),
        #[cfg(feature = "watchdog")]
        watchdog: (
            drivers_espressif::watchdog::TimerGroupWatchdog::new(peripherals.TIMG1),
            // Allow for the initial LittleFS format and graphical startup on emulated flash.
            core::time::Duration::from_secs(30),
        ),
        sessions: &[session::CONSOLE],
    };
    firmware::run_with_wifi(board, drivers_espressif::wifi::Hardware::Unavailable)
}

#[panic_handler]
fn panic(information: &PanicInfo<'_>) -> ! {
    #[cfg(feature = "crash")]
    {
        firmware::crash::panic(information, crash_metadata(), || {
            esp_println::println!("Xila panic: report captured");
        })
    }
    #[cfg(not(feature = "crash"))]
    {
        esp_println::println!("Xila panic: {information}");
        loop {
            core::hint::spin_loop();
        }
    }
}
