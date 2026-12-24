//! The GPIO devices of the development board: `/devices/gpio/pin<number>`.
//!
//! The controller exposes the pins that the headers of the ESP32-S3-DevKitC-1
//! give to the application. It withholds every other pin. [`USED_BY_BOARD`]
//! collects the pins with another function, and the build fails when one of
//! them is also in [`EXPOSED`] (decision 0036).

use drivers_espressif::{
    chips::LINES,
    shared::{Gpio, pins_mask},
};

/// Pins of the headers.
const EXPOSED: [u8; 18] = [
    1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 21,
];

/// Strapping pins, also the BOOT button on GPIO0.
const STRAPPING: &[u8] = &[0, 3, 45, 46];

/// USB D- and D+.
const USB: &[u8] = &[19, 20];

/// Flash and PSRAM of the module.
const MODULE_MEMORY: &[u8] = &[26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37];

/// JTAG.
const JTAG: &[u8] = &[39, 40, 41, 42];

/// The console on UART0: transmit 43, receive 44.
const CONSOLE: &[u8] = &[43, 44];

/// The RGB LED: 48 on the board v1.0 and 38 on v1.1.
const RGB_LED: &[u8] = &[38, 48];

/// A level of 1.8 V on some modules.
const LOW_VOLTAGE: &[u8] = &[47];

/// Pins that the GPIO controller must not hand out.
const USED_BY_BOARD: u64 = pins_mask(STRAPPING)
    | pins_mask(USB)
    | pins_mask(MODULE_MEMORY)
    | pins_mask(JTAG)
    | pins_mask(CONSOLE)
    | pins_mask(RGB_LED)
    | pins_mask(LOW_VOLTAGE);

/// The data pin of the 1-Wire bus. It is not a GPIO device then.
const ONE_WIRE_PINS: u64 = if cfg!(feature = "one_wire") {
    pins_mask(&[7])
} else {
    0
};

const _: () = assert!(
    pins_mask(&EXPOSED) & USED_BY_BOARD == 0 && ONE_WIRE_PINS & !pins_mask(&EXPOSED) == 0,
    "An exposed GPIO pin is also used by the board"
);

// SAFETY: the mask excludes pins outside `EXPOSED` and reserves the 1-Wire pin.
static CONTROLLER: Gpio = unsafe { Gpio::new(LINES, !pins_mask(&EXPOSED) | ONE_WIRE_PINS) };

/// The controller of the header pins.
pub(super) fn controller() -> &'static Gpio {
    &CONTROLLER
}
