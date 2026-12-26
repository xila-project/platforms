use core::cell::Cell;

use critical_section::Mutex;
use embassy_nrf::gpio::{AnyPin, Flex, OutputDrive, Pull as NrfPull};
use embedded_hal::digital::{
    Error as DigitalError, ErrorKind, ErrorType, InputPin, OutputPin, StatefulOutputPin,
};
use peripherals::gpio::{
    DriveMode, GpioController, InputConfig, LineCapabilities, LineId, OutputConfig, PinState, Pull,
};

use super::logic::{PORT_0_PINS, PORT_1_PINS, is_pin_reserved};

const FULL_CAPABILITIES: LineCapabilities = LineCapabilities {
    input: true,
    output: true,
    pull_up: true,
    pull_down: true,
    open_drain: true,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidLine,
    AlreadyReserved,
}

impl DigitalError for Error {
    fn kind(&self) -> ErrorKind {
        ErrorKind::Other
    }
}

/// nRF52840 GPIO controller over flat pin indices `0..48`.
///
/// Withheld lines do not exist for the controller. A 64-bit mask tracks which
/// lines have a live handle so a pin cannot be requested twice.
pub struct NordicGpio {
    reserved_mask: u64,
    in_use: Mutex<Cell<u64>>,
}

impl NordicGpio {
    /// Creates a controller withholding every pin whose bit is set in `reserved_mask`.
    ///
    /// # Safety
    ///
    /// Every pin index in `0..48` that is not set in `reserved_mask` must remain
    /// unused by every other driver for the lifetime of this controller.
    pub const unsafe fn new(reserved_mask: u64) -> Self {
        Self {
            reserved_mask,
            in_use: Mutex::new(Cell::new(0)),
        }
    }

    fn pin_index(&self, line: LineId) -> Result<u8, Error> {
        let index = u8::try_from(line.offset()).map_err(|_| Error::InvalidLine)?;
        if index >= PORT_0_PINS + PORT_1_PINS || is_pin_reserved(index, self.reserved_mask) {
            return Err(Error::InvalidLine);
        }
        Ok(index)
    }

    fn reserve(&self, index: u8) -> Result<(), Error> {
        let bit = 1u64 << index;
        critical_section::with(|cs| {
            let in_use = self.in_use.borrow(cs);
            let bits = in_use.get();
            if bits & bit != 0 {
                return Err(Error::AlreadyReserved);
            }
            in_use.set(bits | bit);
            Ok(())
        })
    }

    fn release(&self, index: u8) {
        let bit = 1u64 << index;
        critical_section::with(|cs| {
            let in_use = self.in_use.borrow(cs);
            in_use.set(in_use.get() & !bit);
        });
    }
}

fn to_nrf_pull(pull: Pull) -> NrfPull {
    match pull {
        Pull::Disabled => NrfPull::None,
        Pull::Up => NrfPull::Up,
        Pull::Down => NrfPull::Down,
    }
}

impl GpioController for NordicGpio {
    type Error = Error;

    type Input<'a>
        = NordicInput<'a>
    where
        Self: 'a;

    type Output<'a>
        = NordicOutput<'a>
    where
        Self: 'a;

    fn capabilities(&self, line: LineId) -> Option<LineCapabilities> {
        self.pin_index(line).ok().map(|_| FULL_CAPABILITIES)
    }

    fn request_input(&self, line: LineId, config: InputConfig) -> Result<NordicInput<'_>, Error> {
        let index = self.pin_index(line)?;
        self.reserve(index)?;
        // SAFETY: `index` is valid and unreserved, and the reservation above
        // guarantees exclusive ownership until `NordicInput` is dropped.
        let mut pin = Flex::new(unsafe { AnyPin::steal(index) });
        pin.set_as_input(to_nrf_pull(config.pull));
        Ok(NordicInput {
            pin,
            _reservation: Reservation(self, index),
        })
    }

    fn request_output(
        &self,
        line: LineId,
        config: OutputConfig,
    ) -> Result<NordicOutput<'_>, Error> {
        let index = self.pin_index(line)?;
        self.reserve(index)?;
        // SAFETY: see `request_input`.
        let mut pin = Flex::new(unsafe { AnyPin::steal(index) });
        // Drive the requested level before enabling the output driver.
        match config.initial_state {
            PinState::Low => pin.set_low(),
            PinState::High => pin.set_high(),
        }
        match config.drive_mode {
            DriveMode::PushPull => pin.set_as_output(OutputDrive::Standard),
            DriveMode::OpenDrain => {
                pin.set_as_input_output(
                    to_nrf_pull(config.pull),
                    OutputDrive::Standard0Disconnect1,
                );
            }
        }
        Ok(NordicOutput {
            pin,
            _reservation: Reservation(self, index),
        })
    }
}

struct Reservation<'a>(&'a NordicGpio, u8);

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.0.release(self.1);
    }
}

/// Input line handle returned by [`NordicGpio::request_input`].
pub struct NordicInput<'a> {
    // Field order matters: `pin` drops (disconnecting the pad) before `_reservation`
    // clears the reservation bit.
    pin: Flex<'static>,
    _reservation: Reservation<'a>,
}

impl ErrorType for NordicInput<'_> {
    type Error = Error;
}

impl InputPin for NordicInput<'_> {
    fn is_high(&mut self) -> Result<bool, Error> {
        Ok(self.pin.is_high())
    }

    fn is_low(&mut self) -> Result<bool, Error> {
        Ok(self.pin.is_low())
    }
}

/// Output line handle returned by [`NordicGpio::request_output`].
pub struct NordicOutput<'a> {
    // Field order matters: `pin` drops (disconnecting the pad) before `_reservation`
    // clears the reservation bit.
    pin: Flex<'static>,
    _reservation: Reservation<'a>,
}

impl ErrorType for NordicOutput<'_> {
    type Error = Error;
}

impl OutputPin for NordicOutput<'_> {
    fn set_low(&mut self) -> Result<(), Error> {
        self.pin.set_low();
        Ok(())
    }

    fn set_high(&mut self) -> Result<(), Error> {
        self.pin.set_high();
        Ok(())
    }
}

impl StatefulOutputPin for NordicOutput<'_> {
    fn is_set_high(&mut self) -> Result<bool, Error> {
        Ok(self.pin.is_set_high())
    }

    fn is_set_low(&mut self) -> Result<bool, Error> {
        Ok(self.pin.is_set_low())
    }
}
