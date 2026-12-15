//! Espressif's ESP32-P4X-Function-EV-Board: chip revision v3.0 or later,
//! 16 MB of flash, 32 MB of PSRAM and the console on UART0.
//!
//! The firmware does not enable the ESP32-P4 entropy source yet
//! (<https://github.com/xila-project/platforms/issues/410>), so the board has none.
extern crate alloc;

use core::panic::PanicInfo;

use alloc::boxed::Box;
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

/// GPIO numbers that this firmware gives to a driver. A feature that adds a
/// pin adds it here too. The build stops when two entries are equal, so two
/// features cannot share a pin (xila-project/platforms#337).
mod pins {
    pub const CONSOLE_TRANSMIT: u8 = 37;
    pub const CONSOLE_RECEIVE: u8 = 38;
    /// J1 pin 13.
    pub const ANALOG_INPUT: u8 = 20;
    /// J1 pin 15. Pin 14 is the ground for a measurement.
    #[cfg(feature = "pulse-width-modulation")]
    pub const PULSE_OUTPUT: u8 = 6;

    pub const USED: &[u8] = &[
        CONSOLE_TRANSMIT,
        CONSOLE_RECEIVE,
        ANALOG_INPUT,
        #[cfg(feature = "pulse-width-modulation")]
        PULSE_OUTPUT,
    ];
}

const _: () = {
    let mut first = 0;
    while first < pins::USED.len() {
        let mut second = first + 1;
        while second < pins::USED.len() {
            assert!(
                pins::USED[first] != pins::USED[second],
                "two board features use the same GPIO pin"
            );
            second += 1;
        }
        first += 1;
    }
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
        .with_tx(peripherals.GPIO37) // pins::CONSOLE_TRANSMIT
        .with_rx(peripherals.GPIO38); // pins::CONSOLE_RECEIVE

    let real_time_clock = Box::leak(Box::new(
        drivers_espressif::real_time_clock::InternalRealTimeClock::new(
            esp_hal::rtc_cntl::Rtc::new(peripherals.RTC_TIMER),
            i64::try_from(firmware::BUILD_EPOCH)
                .expect("the build date fits in a signed timestamp"),
        ),
    ));
    #[cfg(feature = "pulse-width-modulation")]
    let pwm = {
        use drivers_espressif::peripherals::pwm::EspPwm;
        use esp_hal::rmt::{Rmt, RmtConfig};
        let peripheral =
            Rmt::new(peripherals.RMT, RmtConfig::default()).expect("Failed to initialize RMT");
        // J1 pin 15, GPIO 6. Keep it equal to `pins::PULSE_OUTPUT`.
        let output = EspPwm::new(
            Box::leak(Box::new(peripheral)),
            peripherals.RMT_CH0,
            peripherals.GPIO6,
        )
        .expect("Failed to configure the PWM output");
        Box::leak(Box::new(output))
    };
    firmware::run(Board {
        name: "ESP32-P4X-Function-EV-Board",
        console: serial.into(),
        flash_storage: FlashStorage::new(peripherals.FLASH),
        storage: STORAGE,
        random_device: RandomDevice::from_entropy_source(|_| {
            Err(xila::io_error::Kind::DeviceUnavailable)
        }),
        has_entropy_source: false,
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
        #[cfg(feature = "pulse-width-modulation")]
        pwm: Some(pwm),
        adc: Some(
            EspAdc::new(peripherals.ADC1, peripherals.GPIO20, 110) // pins::ANALOG_INPUT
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
