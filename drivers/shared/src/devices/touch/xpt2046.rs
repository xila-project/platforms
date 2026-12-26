//! XPT2046 resistive touch controller on SPI.
//!
//! The controller is an analog converter without a report register. The driver
//! polls it: one 21-byte SPI transaction measures the pressure, then each axis
//! four times. Use SPI mode 0 and a clock of at most 2 MHz. The interrupt line
//! is not necessary, because the pressure tells if something touches the panel.

use embedded_hal::spi::SpiDevice;

use super::{TouchSensor, TouchTransform};

/// The largest result of a 12-bit conversion.
const FULL_SCALE: u16 = 0x0FFF;

/// Conversions of one sample.
const CONVERSIONS: usize = 10;

/// The control bytes of one sample: 12 bits, differential reference.
///
/// The converter stays on between the conversions (`PD0` set). The last byte
/// turns it off again. The first conversion after a change of the axis is
/// noisy, so the driver ignores it.
const COMMANDS: [u8; CONVERSIONS] = [
    0xB1, // Z1
    0xC1, // Z2
    0x91, 0x91, 0x91, 0x91, // Y
    0xD1, 0xD1, 0xD1, 0xD0, // X
];

/// Each conversion takes 16 clocks. Its result starts one bit after its control
/// byte and overlaps the next control byte.
const TRANSACTION_LENGTH: usize = CONVERSIONS * 2 + 1;

/// The pressure that starts a touch. The Arduino library `XPT2046_Touchscreen`
/// uses the same value.
const PRESS_PRESSURE: u16 = 300;
/// The pressure that keeps a touch. It is lower than [`PRESS_PRESSURE`], so that
/// a light drag does not break into several touches.
const HOLD_PRESSURE: u16 = 200;

/// The largest difference between the samples of one axis. A pressed panel
/// settles in this range, which is about 2 % of the panel.
const MAXIMUM_SPREAD: u16 = 80;

/// The conversion results at the two edges of an axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawRange {
    minimum: u16,
    maximum: u16,
}

impl RawRange {
    /// The results at the first and at the last pixel of the axis. For an axis
    /// that decreases, exchange the values and mirror the axis in
    /// [`TouchTransform`].
    ///
    /// # Panics
    ///
    /// If `minimum` is not less than `maximum`. In a constant, the build fails.
    pub const fn new(minimum: u16, maximum: u16) -> Self {
        assert!(minimum < maximum, "the calibration range is empty");
        Self { minimum, maximum }
    }

    /// Maps a result to a pixel of an axis with `size` pixels.
    fn scale(self, raw: u16, size: u16) -> u16 {
        let offset = u32::from(raw.clamp(self.minimum, self.maximum) - self.minimum);
        let range = u32::from(self.maximum - self.minimum);
        // The offset is not larger than the range, so the result fits.
        (offset * u32::from(size.saturating_sub(1)) / range) as u16
    }
}

/// The calibration of a panel, for the axes of the controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Xpt2046Calibration {
    pub x: RawRange,
    pub y: RawRange,
}

/// An XPT2046 on an SPI bus.
pub struct Xpt2046<SPI> {
    spi: SPI,
    calibration: Xpt2046Calibration,
    transform: TouchTransform,
    last_point: Option<(i16, i16)>,
}

impl<SPI: SpiDevice> Xpt2046<SPI> {
    /// A controller whose results `calibration` maps to the pixels of the panel,
    /// and `transform` to the screen.
    pub const fn new(spi: SPI, calibration: Xpt2046Calibration, transform: TouchTransform) -> Self {
        Self {
            spi,
            calibration,
            transform,
            last_point: None,
        }
    }

    /// Reads the results of [`COMMANDS`].
    fn convert(&mut self) -> Result<[u16; CONVERSIONS], SPI::Error> {
        let mut frame = [0; TRANSACTION_LENGTH];
        for (index, command) in COMMANDS.into_iter().enumerate() {
            frame[index * 2] = command;
        }
        self.spi.transfer_in_place(&mut frame)?;
        Ok(core::array::from_fn(|index| {
            (u16::from_be_bytes([frame[index * 2 + 1], frame[index * 2 + 2]]) >> 3) & FULL_SCALE
        }))
    }

    /// Returns the bus to the caller.
    pub fn release(self) -> SPI {
        self.spi
    }
}

/// The median of three samples, or `None` when they are too far apart.
fn settled(mut samples: [u16; 3]) -> Option<u16> {
    samples.sort_unstable();
    let [low, median, high] = samples;
    (high - low <= MAXIMUM_SPREAD).then_some(median)
}

impl<SPI: SpiDevice> TouchSensor for Xpt2046<SPI> {
    type Error = SPI::Error;

    fn read(&mut self) -> Result<Option<(i16, i16)>, Self::Error> {
        // After a failure, the next good sample must be a new touch.
        let previous = self.last_point.take();
        let [z1, z2, _, y0, y1, y2, _, x0, x1, x2] = self.convert()?;

        let threshold = if previous.is_some() {
            HOLD_PRESSURE
        } else {
            PRESS_PRESSURE
        };
        // Z1 increases and Z2 decreases with the pressure.
        if z1 + (FULL_SCALE - z2) < threshold {
            return Ok(None);
        }

        self.last_point = match (settled([x0, x1, x2]), settled([y0, y1, y2])) {
            // A bus without a controller reads only zeros or only ones. A pressed
            // panel gives neither value.
            (Some(0 | FULL_SCALE), _) | (_, Some(0 | FULL_SCALE)) => None,
            (Some(x), Some(y)) => {
                let (width, height) = if self.transform.swap_axes {
                    (self.transform.height, self.transform.width)
                } else {
                    (self.transform.width, self.transform.height)
                };
                Some(self.transform.apply(
                    self.calibration.x.scale(x, width),
                    self.calibration.y.scale(y, height),
                ))
            }
            // The contact changes: keep the last good point, or wait for the first.
            _ => previous,
        };
        Ok(self.last_point)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::{vec, vec::Vec};

    use embedded_hal::spi::{ErrorKind, ErrorType, Operation};

    use super::*;

    /// The results that the controller gives in one transaction.
    #[derive(Clone, Copy)]
    struct Sample {
        z1: u16,
        z2: u16,
        /// The first value of an axis is the one that the driver ignores.
        x: [u16; 4],
        y: [u16; 4],
    }

    impl Sample {
        /// A firm touch with the results `x` and `y`.
        fn touch(x: u16, y: u16) -> Self {
            Self {
                z1: 900,
                z2: 2800,
                x: [FULL_SCALE, x, x, x],
                y: [FULL_SCALE, y, y, y],
            }
        }

        /// The same sample with the sum of the pressure results `pressure`.
        fn with_pressure(self, pressure: u16) -> Self {
            Self {
                z1: pressure,
                z2: FULL_SCALE,
                ..self
            }
        }

        fn result(&self, command: u8, repetition: usize) -> u16 {
            // Start bit, 12-bit mode and differential reference.
            assert_eq!(command & 0b1000_1100, 0b1000_0000);
            match (command >> 4) & 0b111 {
                0b011 => self.z1,
                0b100 => self.z2,
                0b001 => self.y[repetition],
                0b101 => self.x[repetition],
                channel => panic!("unexpected channel {channel}"),
            }
        }
    }

    /// Answers each transaction with the next step of the script.
    struct ScriptedBus {
        script: Vec<Result<Sample, ErrorKind>>,
        position: usize,
    }

    impl ErrorType for ScriptedBus {
        type Error = ErrorKind;
    }

    impl SpiDevice for ScriptedBus {
        fn transaction(&mut self, operations: &mut [Operation<'_, u8>]) -> Result<(), ErrorKind> {
            let [Operation::TransferInPlace(frame)] = operations else {
                panic!("expected one transfer");
            };
            let step = self.script[self.position];
            self.position += 1;
            let sample = step?;

            let mut previous = None;
            let mut repetition = 0;
            let commands: Vec<u8> = frame.iter().copied().step_by(2).collect();
            let (end, commands) = commands.split_last().unwrap();
            assert_eq!(*end, 0, "the last byte only clocks a result out");
            // The converter must be off after the transaction.
            assert_eq!(commands.last().unwrap() & 0b11, 0);
            assert!(frame.iter().skip(1).step_by(2).all(|byte| *byte == 0));
            frame.fill(0);
            for (index, command) in commands.iter().enumerate() {
                let channel = command & 0xF0;
                repetition = if previous == Some(channel) {
                    repetition + 1
                } else {
                    0
                };
                previous = Some(channel);
                // One busy bit, 12 bits of data, three zeros.
                let [high, low] = (sample.result(*command, repetition) << 3).to_be_bytes();
                frame[index * 2 + 1] = high;
                frame[index * 2 + 2] = low;
            }
            Ok(())
        }
    }

    const CALIBRATION: Xpt2046Calibration = Xpt2046Calibration {
        x: RawRange::new(200, 2600),
        y: RawRange::new(300, 3500),
    };

    /// A 240 x 320 panel without rotation.
    const PORTRAIT: TouchTransform = TouchTransform::identity(240, 320);

    /// Reads one point for each step of the script.
    fn read_all<const N: usize>(
        transform: TouchTransform,
        script: [Result<Sample, ErrorKind>; N],
    ) -> [Result<Option<(i16, i16)>, ErrorKind>; N] {
        let bus = ScriptedBus {
            script: vec![],
            position: 0,
        };
        let mut controller = Xpt2046::new(bus, CALIBRATION, transform);
        controller.spi.script.extend(script);
        let points = core::array::from_fn(|_| controller.read());
        assert_eq!(controller.release().position, N);
        points
    }

    #[test]
    fn maps_the_calibration_range_to_the_panel() {
        let points = read_all(
            PORTRAIT,
            [
                Ok(Sample::touch(200, 300)),
                Ok(Sample::touch(1400, 1900)),
                Ok(Sample::touch(2600, 3500)),
                // The panel can give results outside the range at its edges.
                Ok(Sample::touch(150, 3700)),
            ],
        );
        assert_eq!(
            points,
            [(0, 0), (119, 159), (239, 319), (0, 319)].map(|point| Ok(Some(point)))
        );
    }

    #[test]
    fn rotates_the_calibrated_point() {
        let landscape = TouchTransform {
            swap_axes: true,
            mirror_y: true,
            ..TouchTransform::identity(320, 240)
        };
        let points = read_all(
            landscape,
            [Ok(Sample::touch(200, 3500)), Ok(Sample::touch(2600, 300))],
        );
        assert_eq!(points, [Ok(Some((319, 239))), Ok(Some((0, 0)))]);
    }

    #[test]
    fn a_touch_needs_more_pressure_to_start_than_to_continue() {
        let sample = Sample::touch(200, 300);
        let points = read_all(
            PORTRAIT,
            [
                Ok(sample.with_pressure(0)),
                Ok(sample.with_pressure(299)),
                Ok(sample.with_pressure(300)),
                Ok(sample.with_pressure(200)),
                Ok(sample.with_pressure(199)),
                Ok(sample.with_pressure(299)),
            ],
        );
        let touched = Ok(Some((0, 0)));
        assert_eq!(
            points,
            [Ok(None), Ok(None), touched, touched, Ok(None), Ok(None)]
        );
    }

    #[test]
    fn one_noisy_sample_does_not_move_the_point() {
        let mut sample = Sample::touch(1400, 1900);
        sample.x = [0, 1400, 1400 + MAXIMUM_SPREAD, 1400];
        assert_eq!(read_all(PORTRAIT, [Ok(sample)]), [Ok(Some((119, 159)))]);
    }

    #[test]
    fn an_unsettled_sample_keeps_the_last_point() {
        let mut unsettled = Sample::touch(1400, 1900);
        unsettled.y[2] = 1900 + MAXIMUM_SPREAD + 1;
        let points = read_all(
            PORTRAIT,
            [
                Ok(unsettled),
                Ok(Sample::touch(200, 300)),
                Ok(unsettled),
                Ok(unsettled.with_pressure(0)),
            ],
        );
        assert_eq!(
            points,
            [Ok(None), Ok(Some((0, 0))), Ok(Some((0, 0))), Ok(None)]
        );
    }

    #[test]
    fn a_bus_without_a_controller_is_not_a_touch() {
        let constant = |value| Sample {
            z1: value,
            z2: value,
            x: [value; 4],
            y: [value; 4],
        };
        assert_eq!(
            read_all(PORTRAIT, [Ok(constant(0)), Ok(constant(FULL_SCALE))]),
            [Ok(None), Ok(None)]
        );
    }

    #[test]
    fn a_bus_error_ends_the_touch() {
        let light = Sample::touch(200, 300).with_pressure(HOLD_PRESSURE);
        assert_eq!(
            read_all(
                PORTRAIT,
                [
                    Ok(Sample::touch(200, 300)),
                    Err(ErrorKind::Other),
                    Ok(light),
                ],
            ),
            [Ok(Some((0, 0))), Err(ErrorKind::Other), Ok(None)]
        );
    }
}
