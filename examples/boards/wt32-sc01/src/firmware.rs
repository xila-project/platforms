//! Wireless-Tag WT32-SC01 with the ESP32-WROVER-B module.
extern crate alloc;

mod gpio;
mod screen;

use alloc::string::String;
use core::{cell::RefCell, mem::MaybeUninit, panic::PanicInfo};

use critical_section::Mutex;

use alloc::boxed::Box;
use drivers_espressif::peripherals::pwm::{self, EspPwm};
use drivers_espressif::random::RandomDevice;
use esp_hal::{
    clock::CpuClock,
    psram::{Psram, PsramCacheSpeed, PsramConfig},
    timer::timg::TimerGroup,
    uart::{Config as UartConfiguration, Uart},
};
use esp_storage::FlashStorage;
use firmware::{Board, ExternalMemory, MemoryReport, StoragePartition, parse_decimal, session};
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

#[cfg(feature = "crash")]
fn crash_metadata() -> firmware::crash::Metadata {
    firmware::crash::Metadata {
        target: "wt32-sc01",
        firmware_version: env!("CARGO_PKG_VERSION"),
        image_identifier: ESP_APP_DESC.app_elf_sha256(),
    }
}

const STORAGE: StoragePartition = StoragePartition {
    offset: parse_decimal(env!("XILA_STORAGE_OFFSET")) as u32,
    length: parse_decimal(env!("XILA_STORAGE_LENGTH")) as u32,
};

// The primary DRAM linker region is 192 KiB, shared by static data and the
// stack. Reserving 96 KiB here alongside the 96 KiB reclaimed DRAM2 region
// gives 192 KiB of DMA-capable internal heap while keeping about 60 KiB of
// primary DRAM for the main stack. The linker requires at least 40 KiB.
const INTERNAL_HEAP_SIZE: usize = 96 * 1024;
static INTERNAL_HEAP: StaticCell<[MaybeUninit<u8>; INTERNAL_HEAP_SIZE]> = StaticCell::new();

/// esp-hal starts the ESP32 at 80 MHz by default; run it at its 240 MHz
/// maximum. The display bus and UART take their clocks from the 80 MHz APB
/// clock, so their rates do not change.
const CPU_CLOCK: CpuClock = CpuClock::_240MHz;

#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CPU_CLOCK));
    #[cfg(feature = "analog-input")]
    let (random_device, converter) =
        RandomDevice::seeded(peripherals.RNG, peripherals.ADC1, peripherals.I2S0)
            .expect("Failed to seed the random generator");

    let reservation = INTERNAL_HEAP.init_with(|| [MaybeUninit::uninit(); INTERNAL_HEAP_SIZE]);
    // SAFETY: the reservation is exclusive and linked into internal data SRAM.
    let heap = unsafe { firmware::initialize_heap_from_slice(reservation) };
    #[cfg(feature = "crash")]
    let pending_crash = firmware::crash::early_boot(crash_metadata());

    // The Wi-Fi scheduler and its startup watchdog use timer group 0. The
    // ESP32 has no system timer, so with Wi-Fi on, the system time shares
    // timer group 1 with the executor watchdog: the time driver takes the
    // group timer and the supervisor takes the group watchdog.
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

    let serial = Uart::new(peripherals.UART0, UartConfiguration::default())
        .expect("Failed to configure UART0")
        .with_tx(peripherals.GPIO1)
        .with_rx(peripherals.GPIO3);

    // Revision v0.0 has no supported PSRAM mapping. `esp_hal::init` already
    // stops on a chip older than `ESP_HAL_CONFIG_MIN_CHIP_REVISION` (v1.0 in
    // the board build), so this check and the warning about missing PSRAM matter
    // only to a build that lowers that minimum. Later revisions need
    // three things before ordinary allocations may use PSRAM, as in ESP-IDF:
    // - the cache workaround of erratum CPU-3.9 in all code, Rust (the
    //   target's Rust flags) and C (`CFLAGS` of the board build);
    // - atomic operations that keep the compare-and-set instruction off
    //   PSRAM (`drivers_espressif::atomics`);
    // - internal SRAM for what hardware reads or what is used while the flash
    //   is written: DMA buffers (the display bus checks the address), the
    //   flash transfer buffer (on the stack) and the stacks themselves.
    let external = (esp_hal::efuse::chip_revision().major != 0).then(|| {
        let psram = Psram::new(
            peripherals.PSRAM,
            PsramConfig {
                cache_speed: PsramCacheSpeed::PsramCacheF40mS40m,
                ..PsramConfig::default()
            },
        );
        let (start, size) = psram.raw_parts();
        // SAFETY: the heap is the only owner of this PSRAM mapping.
        let registered = unsafe { heap.init_psram_from_hal(&psram) };
        ExternalMemory {
            start: start as usize,
            size,
            registered,
        }
    });

    let ledc = pwm::initialize(peripherals.LEDC);
    let (display, report) = match screen::start(
        screen::Pins {
            spi: peripherals.SPI2,
            dma: peripherals.DMA_SPI2,
            data: peripherals.GPIO13,
            clock: peripherals.GPIO14,
            select: peripherals.GPIO15,
            command_data: peripherals.GPIO21,
            reset: peripherals.GPIO22,
            backlight: peripherals.GPIO23,
            i2c: peripherals.I2C0,
            touch_data: peripherals.GPIO18,
            touch_clock: peripherals.GPIO19,
        },
        &ledc,
    ) {
        Ok((display, identifiers)) => (Some(display), Ok(identifiers)),
        Err(error) => (None, Err(error)),
    };
    critical_section::with(|section| SCREEN_REPORT.borrow(section).replace(Some(report)));

    let real_time_clock = Box::leak(Box::new(
        drivers_espressif::real_time_clock::InternalRealTimeClock::new(
            esp_hal::rtc_cntl::Rtc::new(peripherals.RTC_TIMER),
            i64::try_from(firmware::BUILD_EPOCH)
                .expect("the build date fits in a signed timestamp"),
        ),
    ));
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
            peripherals.RMT_CH1,
            peripherals.GPIO27,
        )
        .expect("Failed to configure the 1-Wire bus")
    };

    let board = Board {
        #[cfg(feature = "crash")]
        pending_crash,
        name: "WT32-SC01",
        console: serial.into(),
        flash_storage: FlashStorage::new(peripherals.FLASH),
        storage: STORAGE,
        #[cfg(feature = "analog-input")]
        random_device,
        #[cfg(not(feature = "analog-input"))]
        random_device: RandomDevice::new(peripherals.RNG, peripherals.ADC1, peripherals.I2S0),
        has_entropy_source: true,
        check_random_device: true,
        memory: MemoryReport {
            internal_sram_size: 520 * 1024,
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
            .with_options(if external.is_some_and(|memory| memory.registered) {
                firmware::wasm::LaunchOptions::with_limits(512 * 1024, 512 * 1024, 16 * 1024, 4096)
            } else {
                firmware::WasmRunner::INTERNAL_LIMITS
            }),
        ),
        memory_check: Some(check_external_memory),
        system_check: Some(log_screen_report),
        sd_card: None,
        gpio: Some(gpio::controller()),
        #[cfg(feature = "can")]
        can: Some(firmware::can_controller(
            peripherals.TWAI0,
            peripherals.GPIO26,
            peripherals.GPIO25,
            cfg!(feature = "can-loopback"),
        )),
        #[cfg(feature = "analog-input")]
        adc: Some(
            drivers_espressif::peripherals::adc::EspAdc::new(converter, peripherals.GPIO34, 110)
                .expect("Failed to configure the analog input"),
        ),
        #[cfg(not(feature = "analog-input"))]
        adc: None,
        pwm: Some(Box::leak(Box::new(
            EspPwm::new(ledc, peripherals.GPIO33).expect("Failed to configure the PWM output"),
        ))),
        #[cfg(feature = "one_wire")]
        one_wire: Some(one_wire),
        real_time_clock: Some(real_time_clock),
        #[cfg(feature = "watchdog")]
        watchdog: (
            executor_watchdog,
            // With Wi-Fi, 60 seconds let the 30-second Wi-Fi startup watchdog
            // fire first, as on the WT32-SC01 Plus. Without it, 30 seconds
            // allow for synchronous flash operations on this board.
            core::time::Duration::from_secs(if cfg!(feature = "wifi") { 60 } else { 30 }),
        ),
        sessions: session::for_display(display.is_some()),
        display,
    };
    #[cfg(feature = "wifi")]
    {
        firmware::run_with_wifi(
            board,
            drivers_espressif::wifi::Hardware::Station(drivers_espressif::wifi::Peripherals {
                radio: peripherals.WIFI,
                scheduler_timer: peripherals.TIMG0,
            }),
        )
    }
    #[cfg(not(feature = "wifi"))]
    firmware::run(board)
}

type ScreenReport = Result<(u8, u8), String>;
static SCREEN_REPORT: Mutex<RefCell<Option<ScreenReport>>> = Mutex::new(RefCell::new(None));

fn log_screen_report() {
    match critical_section::with(|section| SCREEN_REPORT.borrow(section).take()) {
        Some(Ok((chip, vendor))) => xila::log::information!(
            "Xila: ST7796 on HSPI, FT6336U chip {chip:#04x}, vendor {vendor:#04x}"
        ),
        Some(Err(error)) => xila::log::error!("Xila: the screen is off, {error}"),
        None => {}
    }
}

fn check_external_memory(report: &MemoryReport) {
    if report.external.is_none() {
        xila::log::warning!("Xila: PSRAM unavailable on ESP32 revision v0.0");
    }
    firmware::psram_self_test::run(firmware::heap(), report);
    #[cfg(feature = "hardware-atomics-probe")]
    probe_hardware_atomics(report);
}

/// Reports what the compare-and-set instruction does on a word in PSRAM, for
/// the record: the firmware never uses it there. A working instruction
/// returns the old value both times and stores only the first time. This
/// single-threaded probe cannot show a lack of atomicity.
#[cfg(feature = "hardware-atomics-probe")]
fn probe_hardware_atomics(report: &MemoryReport) {
    use alloc::vec::Vec;
    use drivers_espressif::atomics::xila_esp32_hardware_compare_and_set;

    let Some(external) = report.external.filter(|external| external.registered) else {
        return;
    };
    let mut words: Vec<u32> = Vec::new();
    if words.try_reserve_exact(4096).is_err() {
        xila::log::error!("Xila: hardware compare-and-set probe could not allocate");
        return;
    }
    words.push(5);
    let word = words.as_mut_ptr();
    if !(external.start..external.start + external.size).contains(&(word as usize)) {
        xila::log::warning!("Xila: hardware compare-and-set probe skipped: not in PSRAM");
        return;
    }
    xila::log::information!("Xila: probing the hardware compare-and-set on PSRAM at {word:p}");
    // SAFETY: the word is valid, aligned and exclusive. It is in PSRAM on
    // purpose: the result is only reported.
    let (matched, stored, mismatched, kept) = unsafe {
        let matched = xila_esp32_hardware_compare_and_set(word, 5, 9);
        let stored = word.read_volatile();
        let mismatched = xila_esp32_hardware_compare_and_set(word, 5, 13);
        (matched, stored, mismatched, word.read_volatile())
    };
    xila::log::information!(
        "Xila: hardware compare-and-set on PSRAM: a match returned {matched} and left {stored} \
         (5 and 9 when it works), a mismatch returned {mismatched} and left {kept} (9 and 9)"
    );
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
