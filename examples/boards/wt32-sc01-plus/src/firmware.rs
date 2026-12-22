//! Wireless-Tag WT32-SC01 Plus: an ESP32-S3 on the WT32-S3-WROVER-N16R2
//! module, with 16 MB of flash and 2 MB of quad SPI PSRAM.
//!
//! - Console: the USB-C port is wired to the chip's USB pins (GPIO 19 and 20),
//!   with no USB to UART bridge. By default the console, the logger and panic
//!   messages use the USB Serial/JTAG controller (303a:1001). With the
//!   `usb-serial` feature, the USB OTG controller uses the PHY and the console
//!   runs over CDC-ACM. The `usb-human-interface` feature also adds HID. See
//!   the board README for download mode and recovery.
//! - Clocks: the CPU runs at 240 MHz, and the flash, in quad I/O mode, and
//!   the PSRAM at 80 MHz. Enable the `boot-benchmark` feature to log their
//!   speed once at boot.
//! - PSRAM: added to the heap, and checked at boot by [`firmware::psram_self_test`].
//! - Flash: 16 MB, partitioned by `layout.toml`.
//! - microSD card: a slot that carries the card's clock on GPIO 39, command
//!   on GPIO 40, data 0 on GPIO 38 and data 3 (chip select) on GPIO 41. The
//!   firmware reads the card in native SD mode with a 1-bit bus, at boot only:
//!   the slot has no card-detect line. GPIO 38 also carries the RS-485
//!   connector's receive line (see the board's README), which this firmware
//!   does not use.
//! - Screen: a 480 × 320 ST7796 panel on the 8080 bus, its dimmable backlight and an
//!   FT6336U touch panel, in [`screen`]. The graphical shell runs on it, and
//!   the command-line shell on the console, as two sessions.
//! - GPIO: free pins of the Extended IO connector, mounted at
//!   `/devices/gpio/pin<number>`, in [`gpio`].
//! - Speaker: the NS4168 amplifier on I2S (GPIO 35 to 37), mounted at
//!   `/devices/audio/playback` with the default `speaker` feature, or as a raw
//!   I2S node at `/devices/i2s/amplifier` with the `i2s` feature.
//! - PWM: GPIO 11 of the Extended IO connector, mounted at `/devices/pwm/main`.
//! - WebAssembly runtime: mounted at `/applications/executables/wasm` with
//!   the WAMR classic interpreter by default (applications decision 0047);
//!   large guest buffers (4096 bytes and up, including guest linear memory and
//!   module source) land in PSRAM.

extern crate alloc;

use alloc::{boxed::Box, format};
use core::panic::PanicInfo;

#[cfg(not(feature = "crash"))]
use core::fmt::Write;

#[cfg(feature = "i2s")]
use drivers_espressif::peripherals::i2s;
use drivers_espressif::peripherals::pwm::{self, EspPwm};
#[cfg(feature = "speaker")]
use drivers_espressif::speaker;
use drivers_espressif::{random::RandomDevice, sd_card::SdCard};
use drivers_shared::devices::SectorBlockDevice;
#[cfg(any(feature = "speaker", feature = "i2s"))]
use esp_hal::i2s::master::I2s;

// The amplifier has one I2S controller.
#[cfg(all(feature = "speaker", feature = "i2s"))]
compile_error!("the `speaker` and `i2s` features use the same I2S controller: enable one");
#[cfg(any(not(feature = "usb-serial"), not(feature = "crash")))]
use esp_hal::usb::usb_serial_jtag::{Config as UsbSerialJtagConfig, UsbSerialJtag};
use esp_hal::{
    clock::CpuClock,
    peripherals::{GPIO38, GPIO39, GPIO40, GPIO41, SDHOST},
    psram::{FlashFreq, Psram, PsramConfig, PsramMode, SpiRamFreq},
    timer::systimer::SystemTimer,
};
use firmware::{
    Board, ExternalMemory, MemoryReport, OpenedSdCard, SdCardSlot, StoragePartition, parse_decimal,
    session,
};

#[cfg(feature = "boot-benchmark")]
mod boot_benchmark;
mod gpio;
mod screen;

esp_bootloader_esp_idf::esp_app_desc!();

#[cfg(feature = "crash")]
fn crash_metadata() -> firmware::crash::Metadata {
    firmware::crash::Metadata {
        target: "wt32-sc01-plus",
        firmware_version: env!("CARGO_PKG_VERSION"),
        image_identifier: ESP_APP_DESC.app_elf_sha256(),
    }
}

/// The `storage` partition of `layout.toml`.
const STORAGE: StoragePartition = StoragePartition {
    offset: parse_decimal(env!("XILA_STORAGE_OFFSET")) as u32,
    length: parse_decimal(env!("XILA_STORAGE_LENGTH")) as u32,
};

/// The CPU clock. esp-hal's default for the ESP32-S3 is 80 MHz; 240 MHz is the
/// chip's maximum and ESP-IDF's usual setting. The peripherals this board uses
/// take their clocks from the 80 MHz APB clock, the crystal or the PLL, not
/// from the CPU clock, so their rates do not change.
const CPU_CLOCK: CpuClock = CpuClock::_240MHz;

/// The PSRAM clock. esp-hal's default is 40 MHz. ESP-IDF supports quad PSRAM
/// at 80 MHz with quad flash at 80 MHz on the ESP32-S3: both share one clock,
/// and only 120 MHz needs the phase calibration that esp-hal does not do.
/// esp-hal then divides an 80 MHz memory SPI core clock by one for both.
const PSRAM_FREQUENCY: SpiRamFreq = SpiRamFreq::Freq80m;

/// The flash clock. The PSRAM setup reprograms the flash clock divider too, so
/// this, not the image header, sets the flash clock once the firmware runs.
const FLASH_FREQUENCY: FlashFreq = FlashFreq::FlashFreq80m;

#[cfg(all(xila_https_client, feature = "usb-human-interface"))]
fn initialize_heap() -> &'static drivers_espressif::memory::MemoryManager {
    use core::mem::MaybeUninit;

    // Leave 4 KiB more internal SRAM for the main stack when the build has
    // both the HTTPS client and the USB human interface. The board linker
    // still checks the 40 KiB minimum.
    const HEAP_SIZE: usize = firmware::HEAP_SIZE - 4 * 1024;
    static mut HEAP: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];

    // SAFETY: This reservation is in internal data SRAM. Main calls this
    // function once, before starting the firmware.
    unsafe { firmware::initialize_heap_from_slice(&mut *(&raw mut HEAP)) }
}

#[esp_hal::main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CPU_CLOCK));
    #[cfg(not(all(xila_https_client, feature = "usb-human-interface")))]
    let heap = firmware::initialize_heap();
    #[cfg(all(xila_https_client, feature = "usb-human-interface"))]
    let heap = initialize_heap();
    #[cfg(feature = "crash")]
    let pending_crash = firmware::crash::early_boot(crash_metadata());

    // Quad SPI PSRAM. Probing for octal PSRAM first, as the automatic mode
    // does, would drive pins the module does not use for it.
    let psram = Psram::new(
        peripherals.PSRAM,
        PsramConfig {
            mode: PsramMode::QuadSpi,
            ram_frequency: PSRAM_FREQUENCY,
            flash_frequency: FLASH_FREQUENCY,
            ..PsramConfig::default()
        },
    );
    let (start, size) = psram.raw_parts();
    // SAFETY: The detected PSRAM is reserved exclusively for this allocator.
    let registered = unsafe { heap.init_psram_from_hal(&psram) };

    let system_timer = SystemTimer::new(peripherals.SYSTIMER);
    drivers_espressif::time::initialize(system_timer.alarm0);
    #[cfg(feature = "power-management")]
    drivers_espressif::executor::initialize_light_sleep(
        peripherals.LPWR,
        !cfg!(feature = "usb-serial"),
    );

    // USB Serial/JTAG and USB OTG share the same USB PHY.
    #[cfg(not(feature = "usb-serial"))]
    let console = UsbSerialJtag::new(
        peripherals.USB_DEVICE,
        peripherals.GPIO20,
        peripherals.GPIO19,
        UsbSerialJtagConfig::default(),
    )
    .expect("GPIO19 and GPIO20 are the USB Serial/JTAG pins")
    .into();
    #[cfg(all(feature = "usb-serial", not(feature = "usb-human-interface")))]
    let console = drivers_espressif::usb_device::serial_console(
        peripherals.USB_FS,
        peripherals.GPIO20,
        peripherals.GPIO19,
    )
    .expect("The USB device was already initialized");
    #[cfg(feature = "usb-human-interface")]
    let usb_human_interface = drivers_espressif::human_interface::UsbHumanInterface::new(
        peripherals.USB_FS,
        peripherals.GPIO20,
        peripherals.GPIO19,
        drivers_espressif::usb_device::UsbDeviceConfig {
            product: Some("Xila USB console and human interface"),
            ..Default::default()
        },
    )
    .expect("The USB human interface device was already initialized");
    #[cfg(feature = "usb-human-interface")]
    let console = usb_human_interface.console;

    let ledc = pwm::initialize(peripherals.LEDC);
    let display = screen::start(
        screen::Pins {
            lcd_cam: peripherals.LCD_CAM,
            dma: peripherals.DMA_CH0,
            data: (
                peripherals.GPIO9,
                peripherals.GPIO46,
                peripherals.GPIO3,
                peripherals.GPIO8,
                peripherals.GPIO18,
                peripherals.GPIO17,
                peripherals.GPIO16,
                peripherals.GPIO15,
            ),
            write_clock: peripherals.GPIO47,
            command_data: peripherals.GPIO0,
            reset: peripherals.GPIO4,
            backlight: peripherals.GPIO45,
            i2c: peripherals.I2C0,
            touch_data: peripherals.GPIO6,
            touch_clock: peripherals.GPIO5,
        },
        &ledc,
    );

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
            peripherals.RMT_CH4,
            peripherals.GPIO13,
        )
        .expect("Failed to configure the 1-Wire bus")
    };
    // Wireless-Tag WT32-SC01 Plus datasheet V1.9, table 7 and AUDIO schematic.
    // The public ESPBoards pin table agrees. See the board README for both links.
    // R9 pulls the amplifier CTRL pin high. There is no enable or mute GPIO.
    #[cfg(feature = "speaker")]
    let speaker = Box::new(move || {
        I2s::new(
            peripherals.I2S0,
            peripherals.DMA_CH1,
            speaker::configuration(),
        )
        .map(|controller| {
            controller
                .into_async()
                .i2s_tx
                .with_bclk(peripherals.GPIO36)
                .with_ws(peripherals.GPIO35)
                .with_dout(peripherals.GPIO37)
                .build()
        })
    });
    #[cfg(feature = "i2s")]
    let i2s = {
        let configuration = i2s::Configuration::default();
        let hardware = i2s::hardware_configuration(&configuration)
            .expect("The default I2S configuration is supported");
        i2s::Node {
            name: "amplifier",
            transmitter: I2s::new(peripherals.I2S0, peripherals.DMA_CH1, hardware).map(
                |controller| {
                    controller
                        .i2s_tx
                        .with_bclk(peripherals.GPIO36)
                        .with_ws(peripherals.GPIO35)
                        .with_dout(peripherals.GPIO37)
                        .build()
                },
            ),
            port: i2s::Port::I2s0,
            configuration,
            // Eight 1,008-byte descriptors of whole frames: 21 ms of 8-byte
            // frames at 48 kHz, enough for the waits measured (platforms#577).
            buffer_bytes: 8064,
        }
    };

    #[cfg(feature = "log-ring")]
    {
        static LOG_RING: firmware::log_ring::RingBuffer<4096> =
            firmware::log_ring::RingBuffer::new();
        firmware::log_ring::install(&LOG_RING);
    }

    let board = Board {
        #[cfg(feature = "crash")]
        pending_crash,
        name: "WT32-SC01 Plus",
        console,
        flash: peripherals.FLASH,
        storage: STORAGE,
        random_device: RandomDevice::new(peripherals.RNG, peripherals.ADC1),
        has_entropy_source: true,
        check_random_device: true,
        memory: MemoryReport {
            internal_sram_size: 512 * 1024,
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
                    512 * 1024,
                    1280 * 1024,
                    128 * 1024,
                    4096,
                )
            } else {
                firmware::WasmRunner::INTERNAL_LIMITS
            }),
        ),
        memory_check: Some(check_memory),
        system_check: Some(screen::log_report),
        sd_card: Some(sd_card_slot(
            peripherals.SDHOST,
            peripherals.GPIO39,
            peripherals.GPIO40,
            peripherals.GPIO38,
            peripherals.GPIO41,
        )),
        gpio: Some(gpio::controller()),
        #[cfg(feature = "can")]
        can: Some(firmware::can_controller(
            peripherals.TWAI0,
            peripherals.GPIO21,
            peripherals.GPIO14,
            cfg!(feature = "can-loopback"),
        )),
        #[cfg(feature = "one_wire")]
        one_wire: Some(one_wire),
        #[cfg(feature = "speaker")]
        speaker,
        #[cfg(feature = "i2s")]
        i2s: Some(i2s),
        #[cfg(feature = "usb-human-interface")]
        human_interface: Some(usb_human_interface.controller),
        pwm: Some(Box::leak(Box::new(
            EspPwm::new(ledc, peripherals.GPIO11).expect("Failed to configure the PWM output"),
        ))),
        real_time_clock: Some(real_time_clock),
        #[cfg(feature = "watchdog")]
        watchdog: (
            drivers_espressif::watchdog::TimerGroupWatchdog::new(peripherals.TIMG1),
            // Leave 15 seconds of pass budget beyond the 30-second Wi-Fi startup watchdog.
            core::time::Duration::from_secs(60),
        ),
        sessions: session::for_display(display.is_some()),
        display,
    };
    firmware::run_with_wifi(
        board,
        drivers_espressif::wifi::Hardware::Station(drivers_espressif::wifi::Peripherals {
            radio: peripherals.WIFI,
            scheduler_timer: peripherals.TIMG0,
        }),
    )
}

/// The microSD slot. The firmware opens the card at boot, once.
///
/// The slot's lines go through the GPIO matrix to the SDHOST controller, in
/// native SD mode with a 1-bit bus. Data line 3 (`chip_select`) is an output
/// that stays high, so that the card selects SD mode and not SPI mode.
fn sd_card_slot(
    host: SDHOST<'static>,
    clock: GPIO39<'static>,
    command: GPIO40<'static>,
    data0: GPIO38<'static>,
    chip_select: GPIO41<'static>,
) -> SdCardSlot {
    SdCardSlot::new(move || {
        let card = SdCard::open_native(host, clock, command, data0, chip_select)
            .map_err(|error| format!("native SD mode, 1-bit bus: {error}"))?;
        let description = card.describe();
        let device: &'static SectorBlockDevice<_> =
            Box::leak(Box::new(SectorBlockDevice::new(card)));
        Ok(OpenedSdCard::new(description, device))
    })
}

/// The board's memory check: the PSRAM self-test, followed by the boot
/// benchmark when the `boot-benchmark` feature is enabled.
fn check_memory(report: &MemoryReport) {
    firmware::psram_self_test::run(firmware::heap(), report);
    #[cfg(feature = "boot-benchmark")]
    boot_benchmark::run(report);
}

#[panic_handler]
fn panic(information: &PanicInfo<'_>) -> ! {
    #[cfg(feature = "crash")]
    {
        firmware::crash::panic(information, crash_metadata(), || {
            #[cfg(not(feature = "usb-serial"))]
            {
                let registers = esp_hal::peripherals::USB_DEVICE::regs();
                for byte in b"\r\nXila panic: report captured\r\n" {
                    if !registers
                        .ep1_conf()
                        .read()
                        .serial_in_ep_data_free()
                        .bit_is_set()
                    {
                        break;
                    }
                    // SAFETY: The byte is sent only when the FIFO has space.
                    registers
                        .ep1()
                        .write(|writer| unsafe { writer.rdwr_byte().bits(*byte) });
                }
                registers
                    .ep1_conf()
                    .modify(|_, writer| writer.wr_done().set_bit());
                // The host can be absent. Bound the wait so capture still resets.
                for _ in 0..10_000 {
                    if registers.ep1_conf().read().bits() & 0b11 != 0 {
                        break;
                    }
                    core::hint::spin_loop();
                }
            }
        })
    }
    #[cfg(not(feature = "crash"))]
    firmware::panic::restart(|| {
        // SAFETY: the firmware has stopped; nothing else uses the controller and
        // its pins again.
        let (device, dp, dm) = unsafe {
            (
                esp_hal::peripherals::USB_DEVICE::steal(),
                esp_hal::peripherals::GPIO20::steal(),
                esp_hal::peripherals::GPIO19::steal(),
            )
        };
        if let Ok(mut console) = UsbSerialJtag::new(device, dp, dm, UsbSerialJtagConfig::default())
        {
            let _ = write!(console, "\r\nXila panic: {information}\r\n");
            // The write and the flush return an error after 50 ms without a
            // host that reads, so the restart always follows.
            let _ = console.flush();
        }
    })
}
