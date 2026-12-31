//! Espressif QEMU's ESP32-S3 machine: 4 MB of flash, the console on UART0 and
//! the emulator's virtual RGB panel, which renders one test frame at boot.

extern crate alloc;

use alloc::vec::Vec;
use core::panic::PanicInfo;

use drivers_espressif::random::RandomDevice;
use esp_hal::{
    timer::systimer::SystemTimer,
    uart::{Config as UartConfiguration, Uart},
};
use firmware::{
    Board, MemoryReport, session,
    system::{Stage, Step},
};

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

    let real_time_clock = firmware::internal_real_time_clock(peripherals.RTC_TIMER);
    firmware::install_log_ring!(4096);

    let board = Board {
        #[cfg(feature = "crash")]
        pending_crash,
        name: "ESP32-S3 (Espressif QEMU)",
        console: serial.into(),
        flash: peripherals.FLASH,
        storage: firmware::storage_partition!(),
        random_device: RandomDevice::new(peripherals.RNG, peripherals.ADC1),
        memory: MemoryReport {
            internal_sram_size: 512 * 1024,
            external: None,
        },
        #[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
        wasm_runner: firmware::WasmRunner::new(firmware::wasm::LaunchOptions::with_limits(
            64 * 1024,
            128 * 1024,
            64 * 1024,
            1024,
        )),
        memory_check: Some(firmware::native::log_self_test),
        real_time_clock,
        #[cfg(feature = "watchdog")]
        watchdog: (
            drivers_espressif::watchdog::TimerGroupWatchdog::new(peripherals.TIMG1),
            // Allow for the initial LittleFS format and graphical startup on emulated flash.
            core::time::Duration::from_secs(30),
        ),
        devices: Vec::new(),
        steps: [
            firmware::check_random_device(),
            Step::new(Stage::Programs, "screen", async |_| display::render()),
        ]
        .into(),
        sessions: &[session::CONSOLE],
    };
    firmware::run_with_wifi(board, drivers_espressif::wifi::Hardware::Unavailable)
}

#[panic_handler]
fn panic(information: &PanicInfo<'_>) -> ! {
    #[cfg(feature = "crash")]
    {
        firmware::crash::panic(information, crash_metadata(), |backtrace| {
            esp_println::println!("Xila panic: report captured{backtrace}");
        })
    }
    #[cfg(not(feature = "crash"))]
    {
        firmware::panic::restart(|backtrace| {
            esp_println::println!("Xila panic: {information}{backtrace}")
        })
    }
}
