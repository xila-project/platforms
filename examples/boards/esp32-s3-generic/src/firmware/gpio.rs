//! The GPIO devices of the development board: `/devices/gpio/pin<number>`.
//!
//! The controller exposes the pins that the headers of the ESP32-S3-DevKitC-1
//! give to the application. It withholds the strapping pins, the pins of the
//! flash and of the PSRAM of the module, USB, JTAG, the console and the pins of
//! the RGB LED (38 or 48). GPIO47 has a level of 1.8 V on some modules.

use drivers_espressif::{
    chips::LINES,
    shared::{Gpio, pins_mask},
};

const EXPOSED: u64 = pins_mask(&[
    1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 21,
]);

/// The data pin of the 1-Wire bus. It is not a GPIO device then.
const ONE_WIRE: u64 = if cfg!(feature = "one_wire") {
    pins_mask(&[7])
} else {
    0
};

// SAFETY: the mask excludes the pins that the board uses and the 1-Wire pin.
static CONTROLLER: Gpio = unsafe { Gpio::new(LINES, !EXPOSED | ONE_WIRE) };

/// The controller of the header pins.
pub(super) fn controller() -> &'static Gpio {
    &CONTROLLER
}
