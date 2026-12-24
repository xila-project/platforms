//! Goodix GT911 capacitive touch controller on I2C.

use embedded_hal::i2c::I2c;

use super::{TouchSensor, TouchTransform};

const PRODUCT_REGISTER: u16 = 0x8140;
const STATUS_REGISTER: u16 = 0x814E;
const READY: u8 = 0x80;
const MAXIMUM_POINTS: u8 = 5;

/// The board selects the 7-bit address with the interrupt pin during reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Gt911Address {
    InterruptLow = 0x5D,
    InterruptHigh = 0x14,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gt911Error<E> {
    Bus(E),
    UnexpectedProduct,
    InvalidResolution,
    InvalidReport,
}

/// A GT911 that reports the first point in screen coordinates.
pub struct Gt911<I2C> {
    i2c: I2C,
    address: Gt911Address,
    transform: TouchTransform,
    last_point: Option<(i16, i16)>,
}

impl<I2C: I2c> Gt911<I2C> {
    /// Check the product identifier after the board completes the reset sequence.
    pub fn new(
        mut i2c: I2C,
        address: Gt911Address,
        transform: TouchTransform,
    ) -> Result<Self, Gt911Error<I2C::Error>> {
        // The largest screen coordinate must fit in the signed pointer type.
        if !(1..=32768).contains(&transform.width) || !(1..=32768).contains(&transform.height) {
            return Err(Gt911Error::InvalidResolution);
        }
        let mut product = [0; 4];
        i2c.write_read(address as u8, &PRODUCT_REGISTER.to_be_bytes(), &mut product)
            .map_err(Gt911Error::Bus)?;
        if product != *b"911\0" {
            return Err(Gt911Error::UnexpectedProduct);
        }
        Ok(Self {
            i2c,
            address,
            transform,
            last_point: None,
        })
    }

    /// Return the bus to the caller.
    pub fn release(self) -> I2C {
        self.i2c
    }
}

impl<I2C: I2c> TouchSensor for Gt911<I2C> {
    type Error = Gt911Error<I2C::Error>;

    fn read(&mut self) -> Result<Option<(i16, i16)>, Self::Error> {
        // Read status, track identifier and both coordinates in one transaction.
        let mut report = [0; 6];
        let register = STATUS_REGISTER.to_be_bytes();
        self.i2c
            .write_read(self.address as u8, &register, &mut report)
            .map_err(Gt911Error::Bus)?;
        let [status, track, x_low, x_high, y_low, y_high] = report;
        if status & READY == 0 {
            return Ok(self.last_point);
        }

        let point = match status & 0x0F {
            0 => Ok(None),
            // Track 32 carries proximity data instead of a finger position.
            1..=MAXIMUM_POINTS if track != 32 => {
                let x = u16::from_le_bytes([x_low, x_high]);
                let y = u16::from_le_bytes([y_low, y_high]);
                let (width, height) = if self.transform.swap_axes {
                    (self.transform.height, self.transform.width)
                } else {
                    (self.transform.width, self.transform.height)
                };
                if x < width && y < height {
                    Ok(Some(self.transform.apply(x, y)))
                } else {
                    Err(Gt911Error::InvalidReport)
                }
            }
            _ => Err(Gt911Error::InvalidReport),
        };
        // Each ready report replaces the saved point, even if the report is malformed or the
        // acknowledgement fails. Otherwise, the next poll could repeat an old press.
        self.last_point = point.as_ref().ok().copied().flatten();

        // Acknowledge even a malformed report so the controller can replace it.
        self.i2c
            .write(self.address as u8, &[register[0], register[1], 0])
            .map_err(Gt911Error::Bus)?;
        point
    }
}

#[cfg(test)]
mod tests {
    use embedded_hal::i2c::{ErrorKind, ErrorType, Operation};

    use super::*;

    struct RegisterMap {
        address: u8,
        product: [u8; 4],
        report: [u8; 6],
        fail_read: bool,
        fail_clear: bool,
        fail_after_clear: bool,
        clears: usize,
    }

    impl RegisterMap {
        fn new(address: u8) -> Self {
            Self {
                address,
                product: *b"911\0",
                report: [0; 6],
                fail_read: false,
                fail_clear: false,
                fail_after_clear: false,
                clears: 0,
            }
        }
    }

    impl ErrorType for RegisterMap {
        type Error = ErrorKind;
    }

    impl I2c for RegisterMap {
        fn transaction(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), Self::Error> {
            assert_eq!(address, self.address);
            match operations {
                [Operation::Write(register), Operation::Read(buffer)] => {
                    if self.fail_read {
                        return Err(ErrorKind::Bus);
                    }
                    match *register {
                        [0x81, 0x40] => buffer.copy_from_slice(&self.product),
                        [0x81, 0x4E] => buffer.copy_from_slice(&self.report),
                        _ => panic!("unexpected register"),
                    }
                }
                [Operation::Write(bytes)] => {
                    assert_eq!(*bytes, [0x81, 0x4E, 0]);
                    assert_ne!(self.report[0] & 0x80, 0);
                    if self.fail_clear {
                        return Err(ErrorKind::Bus);
                    }
                    self.report[0] = 0;
                    self.clears += 1;
                    if self.fail_after_clear {
                        return Err(ErrorKind::Bus);
                    }
                }
                _ => panic!("unexpected transaction"),
            }
            Ok(())
        }
    }

    const SCREEN: TouchTransform = TouchTransform::identity(800, 480);

    #[test]
    fn holds_the_last_point_until_a_move_or_release() {
        let transform = TouchTransform {
            swap_axes: true,
            mirror_y: true,
            ..SCREEN
        };
        let mut controller = Gt911::new(
            RegisterMap::new(0x14),
            Gt911Address::InterruptHigh,
            transform,
        )
        .unwrap();
        assert_eq!(controller.read(), Ok(None));

        // Native point (479, 799) on a portrait panel. Ignore the other four points.
        controller.i2c.report = [0x85, 3, 0xDF, 1, 0x1F, 3];
        assert_eq!(controller.read(), Ok(Some((799, 0))));
        controller.i2c.report = [0x0F; 6];
        assert_eq!(controller.read(), Ok(Some((799, 0))));

        controller.i2c.report = [0x81, 3, 5, 0, 20, 0];
        assert_eq!(controller.read(), Ok(Some((20, 474))));
        controller.i2c.report[0] = 0x80;
        assert_eq!(controller.read(), Ok(None));
        assert_eq!(controller.read(), Ok(None));
        assert_eq!(controller.i2c.clears, 3);
    }

    #[test]
    fn rejects_coordinates_outside_the_rotated_panel() {
        let transform = TouchTransform {
            swap_axes: true,
            ..SCREEN
        };
        let mut controller = Gt911::new(
            RegisterMap::new(0x5D),
            Gt911Address::InterruptLow,
            transform,
        )
        .unwrap();
        // Native width is 480 and native height is 800.
        for report in [[0x81, 0, 0xE0, 1, 0, 0], [0x81, 0, 0, 0, 0x20, 3]] {
            controller.i2c.report = report;
            assert_eq!(controller.read(), Err(Gt911Error::InvalidReport));
        }
        assert_eq!(controller.read(), Ok(None));
        assert_eq!(controller.i2c.clears, 2);
    }

    #[test]
    fn rejects_a_resolution_outside_the_pointer_range() {
        for screen in [
            TouchTransform::identity(0, 1),
            TouchTransform::identity(1, 32769),
        ] {
            assert!(matches!(
                Gt911::new(RegisterMap::new(0x5D), Gt911Address::InterruptLow, screen),
                Err(Gt911Error::InvalidResolution)
            ));
        }
    }

    #[test]
    fn propagates_a_failed_product_read() {
        let mut bus = RegisterMap::new(0x5D);
        bus.fail_read = true;
        assert!(matches!(
            Gt911::new(bus, Gt911Address::InterruptLow, SCREEN),
            Err(Gt911Error::Bus(ErrorKind::Bus))
        ));
    }

    #[test]
    fn rejects_another_product() {
        let mut bus = RegisterMap::new(0x5D);
        bus.product = *b"9110";
        assert!(matches!(
            Gt911::new(bus, Gt911Address::InterruptLow, SCREEN),
            Err(Gt911Error::UnexpectedProduct)
        ));
    }

    #[test]
    fn an_invalid_report_clears_the_last_point() {
        let mut controller =
            Gt911::new(RegisterMap::new(0x5D), Gt911Address::InterruptLow, SCREEN).unwrap();
        for report in [
            [0x86, 0, 0, 0, 0, 0],
            [0x81, 32, 0, 0, 0, 0],
            [0x81, 0, 0x20, 3, 0, 0],
            [0x81, 0, 0, 0, 0xE0, 1],
            [0x81, 0, 0xFF, 0xFF, 0, 0],
        ] {
            controller.i2c.report = [0x81, 0, 12, 0, 34, 0];
            assert_eq!(controller.read(), Ok(Some((12, 34))));
            controller.i2c.report = report;
            assert_eq!(controller.read(), Err(Gt911Error::InvalidReport));
            assert_eq!(controller.read(), Ok(None));
        }
        assert_eq!(controller.release().clears, 10);
    }

    #[test]
    fn keeps_a_release_when_the_acknowledgement_fails_after_its_effect() {
        let mut controller =
            Gt911::new(RegisterMap::new(0x5D), Gt911Address::InterruptLow, SCREEN).unwrap();
        controller.i2c.report = [0x81, 0, 7, 0, 8, 0];
        assert_eq!(controller.read(), Ok(Some((7, 8))));
        controller.i2c.report[0] = 0x80;
        controller.i2c.fail_after_clear = true;
        assert_eq!(controller.read(), Err(Gt911Error::Bus(ErrorKind::Bus)));
        assert_eq!(controller.read(), Ok(None));
    }

    #[test]
    fn propagates_read_and_clear_errors() {
        let mut controller =
            Gt911::new(RegisterMap::new(0x5D), Gt911Address::InterruptLow, SCREEN).unwrap();
        controller.i2c.report = [0x81, 0, 7, 0, 8, 0];
        controller.i2c.fail_read = true;
        assert_eq!(controller.read(), Err(Gt911Error::Bus(ErrorKind::Bus)));
        controller.i2c.fail_read = false;
        controller.i2c.fail_clear = true;
        assert_eq!(controller.read(), Err(Gt911Error::Bus(ErrorKind::Bus)));
        controller.i2c.fail_clear = false;
        assert_eq!(controller.read(), Ok(Some((7, 8))));
        assert_eq!(controller.i2c.clears, 1);
    }
}
