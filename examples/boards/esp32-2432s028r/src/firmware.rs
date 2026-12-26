//! The ESP32-2432S028R, the "Cheap Yellow Display": an ESP32-WROOM-32 with
//! 4 MB of flash and no PSRAM.

extern crate alloc;

mod gpio;
mod screen;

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
// stack. Without PSRAM, this board needs a larger internal heap than the
// WT32-SC01: 128 KiB here, alongside the 96 KiB reclaimed DRAM2 region, gives
// 224 KiB of internal heap. The display draw buffers (25,600 bytes) and the
// sessions use it. That leaves the main stack about 53 KiB in this region
// (calculated). The linker requires at least 40 KiB.
const INTERNAL_HEAP_SIZE: usize = 128 * 1024;
static INTERNAL_HEAP: StaticCell<[MaybeUninit<u8>; INTERNAL_HEAP_SIZE]> = StaticCell::new();

/// esp-hal starts the ESP32 at 80 MHz by default; run it at its 240 MHz
/// maximum. The UART and the display bus take their clocks from the 80 MHz
/// APB clock, so their rates do not change.
const CPU_CLOCK: CpuClock = CpuClock::_240MHz;

#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CPU_CLOCK));
    let reservation = INTERNAL_HEAP.init_with(|| [MaybeUninit::uninit(); INTERNAL_HEAP_SIZE]);
    // SAFETY: the reservation is exclusive and linked into internal data SRAM.
    unsafe { firmware::initialize_heap_from_slice(reservation) };

    let timer_group = TimerGroup::new(peripherals.TIMG0);
    drivers_espressif::time::initialize(timer_group.timer0);
    #[cfg(feature = "watchdog")]
    let executor_watchdog = drivers_espressif::watchdog::TimerGroupWatchdog::new(peripherals.TIMG1);

    // The USB-to-UART bridge of the board: UART0, TX GPIO1, RX GPIO3.
    let serial = Uart::new(peripherals.UART0, UartConfiguration::default())
        .expect("Failed to configure UART0")
        .with_tx(peripherals.GPIO1)
        .with_rx(peripherals.GPIO3);

    let ledc = drivers_espressif::peripherals::pwm::initialize(peripherals.LEDC);
    let display = screen::start(
        screen::Pins {
            spi: peripherals.SPI2,
            dma: peripherals.DMA_SPI2,
            data: peripherals.GPIO13,
            clock: peripherals.GPIO14,
            select: peripherals.GPIO15,
            command_data: peripherals.GPIO2,
            backlight: peripherals.GPIO21,
            touch_spi: peripherals.SPI3,
            touch_clock: peripherals.GPIO25,
            touch_data_in: peripherals.GPIO32,
            touch_data_out: peripherals.GPIO39,
            touch_select: peripherals.GPIO33,
        },
        &ledc,
    )
    .expect("Failed to start the screen");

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
        name: "ESP32-2432S028R (Cheap Yellow Display)",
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
        sd_card: None,
        gpio: Some(gpio::controller()),
        pwm: None,
        real_time_clock: Some(real_time_clock),
        #[cfg(feature = "watchdog")]
        watchdog: (executor_watchdog, core::time::Duration::from_secs(30)),
        sessions: session::for_display(true),
        display: Some(display),
    };
    firmware::run(board)
}

#[panic_handler]
fn panic(information: &PanicInfo<'_>) -> ! {
    firmware::panic::restart(|| esp_println::println!("Xila panic: {information}"))
}
