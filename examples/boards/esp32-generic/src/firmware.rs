//! ESP32 firmware for development boards with a serial console only.
//!
//! The firmware uses no board wiring except the serial console. It runs on the
//! ESP32-DevKitC and on boards with the same module and a USB-to-UART bridge
//! on UART0. It leaves the PSRAM of a WROVER module unused: the classic ESP32
//! needs compiler workarounds for it (platforms#448).

extern crate alloc;
use alloc::boxed::Box;

use core::{mem::MaybeUninit, panic::PanicInfo};

use drivers_espressif::random::RandomDevice;
use esp_hal::{
    clock::CpuClock,
    timer::timg::TimerGroup,
    uart::{Config as UartConfiguration, Uart},
};
use firmware::{Board, MemoryReport, StoragePartition, parse_decimal, session};
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

/// The `storage` partition of `layout.toml`.
const STORAGE: StoragePartition = StoragePartition {
    offset: parse_decimal(env!("XILA_STORAGE_OFFSET")) as u32,
    length: parse_decimal(env!("XILA_STORAGE_LENGTH")) as u32,
};

// The primary DRAM linker region is 192 KiB, shared by static data and the
// stack. Reserving 96 KiB here alongside the 96 KiB reclaimed DRAM2 region
// gives 192 KiB of internal heap while keeping about 60 KiB of primary DRAM
// for the main stack. The linker requires at least 40 KiB.
const INTERNAL_HEAP_SIZE: usize = 96 * 1024;
static INTERNAL_HEAP: StaticCell<[MaybeUninit<u8>; INTERNAL_HEAP_SIZE]> = StaticCell::new();

/// esp-hal starts the ESP32 at 80 MHz by default; run it at its 240 MHz
/// maximum. The UART takes its clock from the 80 MHz APB clock, so its rate
/// does not change.
const CPU_CLOCK: CpuClock = CpuClock::_240MHz;

#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CPU_CLOCK));
    let reservation = INTERNAL_HEAP.init_with(|| [MaybeUninit::uninit(); INTERNAL_HEAP_SIZE]);
    // SAFETY: the reservation is exclusive and linked into internal data SRAM.
    unsafe { firmware::initialize_heap_from_slice(reservation) };

    // The ESP32 has no system timer. The Wi-Fi scheduler and its startup
    // watchdog use timer group 0. With Wi-Fi on, the system time shares timer
    // group 1 with the executor watchdog: the time driver takes the group
    // timer and the supervisor takes the group watchdog. Without Wi-Fi, timer
    // group 0 gives the system time and timer group 1 holds the watchdog.
    #[cfg(feature = "wifi")]
    let timer_group = TimerGroup::new(peripherals.TIMG1);
    #[cfg(not(feature = "wifi"))]
    let timer_group = TimerGroup::new(peripherals.TIMG0);
    drivers_espressif::time::initialize(timer_group.timer0);
    #[cfg(all(feature = "watchdog", feature = "wifi"))]
    let executor_watchdog =
        drivers_espressif::watchdog::TimerGroupWatchdog::from_wdt(timer_group.wdt);
    #[cfg(all(feature = "watchdog", not(feature = "wifi")))]
    let executor_watchdog = drivers_espressif::watchdog::TimerGroupWatchdog::new(peripherals.TIMG1);

    // The UART port of the development boards goes through a USB-to-UART
    // bridge on UART0: TX GPIO1, RX GPIO3.
    let serial = Uart::new(peripherals.UART0, UartConfiguration::default())
        .expect("Failed to configure UART0")
        .with_tx(peripherals.GPIO1)
        .with_rx(peripherals.GPIO3);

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
        name: "ESP32 (generic development board)",
        console: serial.into(),
        flash: peripherals.FLASH,
        storage: STORAGE,
        random_device: RandomDevice::new(peripherals.RNG, peripherals.ADC1, peripherals.I2S0),
        has_entropy_source: true,
        check_random_device: true,
        memory: MemoryReport {
            internal_sram_size: 520 * 1024,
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
            .with_options(firmware::WasmRunner::INTERNAL_LIMITS),
        ),
        memory_check: None,
        system_check: None,
        display: None,
        sd_card: None,
        gpio: None,
        real_time_clock: Some(real_time_clock),
        #[cfg(feature = "watchdog")]
        watchdog: (
            executor_watchdog,
            // With Wi-Fi, 60 seconds let the 30-second Wi-Fi startup watchdog
            // fire first. Without it, 30 seconds allow for synchronous flash
            // operations on this board.
            core::time::Duration::from_secs(if cfg!(feature = "wifi") { 60 } else { 30 }),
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
