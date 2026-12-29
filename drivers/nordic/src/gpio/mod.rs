//! General Purpose Input/Output (GPIO) controller for the nRF52840.
//!
//! With the `gpio` feature, `NordicGpio` implements
//! `peripherals::gpio::GpioController`. A board mounts its lines with
//! `drivers_peripherals::DeviceClass::mount`.
//!
//! A line is a flat pin index: `0..32` is P0.00 to P0.31, `32..48` is P1.00 to
//! P1.15.

#[cfg(all(feature = "gpio", target_arch = "arm", target_os = "none"))]
mod controller;
#[cfg(all(feature = "gpio", target_arch = "arm", target_os = "none"))]
pub use controller::*;

/// Number of pins of the nRF52840.
pub const PIN_COUNT: u8 = 48;

/// Returns the pin index of `offset`, unless the pin does not exist or
/// `reserved_mask` withholds it.
pub const fn available_pin(offset: u16, reserved_mask: u64) -> Option<u8> {
    if offset < PIN_COUNT as u16 && reserved_mask & (1u64 << offset) == 0 {
        Some(offset as u8)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_and_absent_pins_are_not_available() {
        let mask = (1u64 << 13) | (1u64 << 47);

        assert_eq!(available_pin(0, mask), Some(0));
        assert_eq!(available_pin(46, mask), Some(46));
        assert_eq!(available_pin(13, mask), None);
        assert_eq!(available_pin(47, mask), None);
        assert_eq!(available_pin(48, 0), None);
        assert_eq!(available_pin(u16::MAX, 0), None);
    }
}
