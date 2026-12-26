//! The GPIO devices of the board: `/devices/gpio/pin<number>` for the free
//! connector pins and for the RGB light.
//!
//! Source: the schematic of the manufacturer, version 0.1 (July 2022). See the
//! README for the pins.

use drivers_espressif::{
    chips::LINES,
    shared::{Gpio, pins_mask},
};

/// The free pins of the connectors P3 and CN1, then the RGB light (active low):
/// red 4, green 16 and blue 17. GPIO 35 is input-only.
const EXPOSED: [u8; 6] = [22, 27, 35, 4, 16, 17];

/// The pins that something on the board uses or drives.
const USED_BY_BOARD: u64 = pins_mask(&[
    1, 3, // Console
    0, // Boot button and download circuit
    6, 7, 8, 9, 10, 11, // Flash of the module
    2, 12, 13, 14, 15, 21, // Display and backlight
    25, 32, 33, 36, 39, // Touch controller
    5, 18, 19, 23, // microSD slot
    26, // Speaker amplifier
    34, // Light sensor
]);

const _: () = assert!(
    pins_mask(&EXPOSED) & USED_BY_BOARD == 0,
    "An exposed GPIO pin is also used by the board"
);

// SAFETY: the mask withholds each pin outside `EXPOSED`.
static CONTROLLER: Gpio = unsafe { Gpio::new(LINES, !pins_mask(&EXPOSED)) };

/// The controller of the exposed pins.
pub(super) fn controller() -> &'static Gpio {
    &CONTROLLER
}
