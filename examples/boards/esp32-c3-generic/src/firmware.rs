//! ESP32-C3 firmware for development boards with a serial console only.
//!
//! The firmware uses no board wiring except the serial console. It runs on the
//! ESP32-C3-DevKitM-1, the ESP32-C3-DevKitC-02 and on boards with the same
//! module and a USB-to-UART bridge on UART0.

extern crate alloc;
use alloc::boxed::Box;

use core::panic::PanicInfo;

use drivers_espressif::random::RandomDevice;
use esp_hal::{
    timer::systimer::SystemTimer,
    uart::{Config as UartConfiguration, Uart},
};
use firmware::{Board, MemoryReport, StoragePartition, parse_decimal, session};

esp_bootloader_esp_idf::esp_app_desc!();

/// The `storage` partition of `layout.toml`.
const STORAGE: StoragePartition = StoragePartition {
    offset: parse_decimal(env!("XILA_STORAGE_OFFSET")) as u32,
    length: parse_decimal(env!("XILA_STORAGE_LENGTH")) as u32,
};

#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    firmware::initialize_heap();

    let system_timer = SystemTimer::new(peripherals.SYSTIMER);
    drivers_espressif::time::initialize(system_timer.alarm0);

    // The UART port of the development boards goes through a USB-to-UART
    // bridge on UART0: TX GPIO21, RX GPIO20.
    let serial = Uart::new(peripherals.UART0, UartConfiguration::default())
        .expect("Failed to configure UART0")
        .with_tx(peripherals.GPIO21)
        .with_rx(peripherals.GPIO20);

    let real_time_clock = Box::leak(Box::new(
        drivers_espressif::real_time_clock::InternalRealTimeClock::new(
            esp_hal::rtc_cntl::Rtc::new(peripherals.RTC_TIMER),
            i64::try_from(firmware::BUILD_EPOCH)
                .expect("the build date fits in a signed timestamp"),
        ),
    ));
    #[cfg(feature = "log-ring")]
    {
        static LOG_RING: firmware::log_ring::RingBuffer<2048> =
            firmware::log_ring::RingBuffer::new();
        firmware::log_ring::install(&LOG_RING);
    }

    let board = Board {
        name: "ESP32-C3 (generic development board)",
        console: serial.into(),
        flash: peripherals.FLASH,
        storage: STORAGE,
        random_device: RandomDevice::new(peripherals.RNG, peripherals.ADC1),
        has_entropy_source: true,
        check_random_device: true,
        memory: MemoryReport {
            internal_sram_size: 400 * 1024,
            external: None,
        },
        memory_check: None,
        system_check: None,
        display: None,
        sd_card: None,
        gpio: None,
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

#[panic_handler]
fn panic(information: &PanicInfo<'_>) -> ! {
    esp_println::println!("Xila panic: {information}");
    loop {
        core::hint::spin_loop();
    }
}
