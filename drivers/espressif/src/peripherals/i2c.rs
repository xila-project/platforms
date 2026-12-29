//! I2C bus controller over esp-hal's master driver.
//!
//! The bus is owned by [`EspI2c`]. An [`EspI2cBus`] holds it until its drop, so at
//! most one transaction can run at a time. 10-bit addressing is not supported by
//! the esp-hal master driver and is reported as unsupported.

use embedded_hal::i2c::{ErrorKind, ErrorType, Operation, SevenBitAddress, TenBitAddress};
use esp_hal::{
    Blocking,
    i2c::master::{Config, Error as HalError, I2c as HalI2c},
    time::Rate,
};
use peripherals::i2c::{BusConfig, Capabilities, Error, I2cController, NoAcknowledge};
use shared::{TryMutex, TryMutexGuard};

/// Highest bus frequency the platform allows. Standard-mode Fast-mode Plus is
/// not validated on the boards yet, so 400 kHz is the limit.
pub const MAX_FREQUENCY_HZ: u32 = 400_000;

/// Owned I2C master. Created once the pins are assigned in chip initialisation.
pub struct EspI2c(TryMutex<HalI2c<'static, Blocking>>);

impl EspI2c {
    pub fn new(bus: HalI2c<'static, Blocking>) -> Self {
        Self(TryMutex::new(bus))
    }
}

impl I2cController for EspI2c {
    type Bus<'a>
        = EspI2cBus<'a>
    where
        Self: 'a;

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            ten_bit: false,
            max_frequency_hz: MAX_FREQUENCY_HZ,
        }
    }

    fn open(&self, config: BusConfig) -> Result<EspI2cBus<'_>, Error> {
        if config.frequency_hz == 0 || config.frequency_hz > MAX_FREQUENCY_HZ {
            return Err(Error::Unsupported);
        }

        let mut bus = self.0.try_lock().ok_or(Error::Busy)?;
        let hal_config = Config::default().with_frequency(Rate::from_hz(config.frequency_hz));
        bus.apply_config(&hal_config)
            .map_err(|_| Error::Unsupported)?;
        Ok(EspI2cBus(bus))
    }
}

/// Reserved bus. Its drop releases the bus.
pub struct EspI2cBus<'a>(TryMutexGuard<'a, HalI2c<'static, Blocking>>);

impl ErrorType for EspI2cBus<'_> {
    type Error = Error;
}

impl embedded_hal::i2c::I2c<SevenBitAddress> for EspI2cBus<'_> {
    fn transaction(
        &mut self,
        address: SevenBitAddress,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Error> {
        let probe = matches!(operations, [Operation::Write(bytes)] if bytes.is_empty());
        embedded_hal::i2c::I2c::<SevenBitAddress>::transaction(&mut *self.0, address, operations)
            .map_err(|error| match error {
                // Some chips cannot distinguish an address NACK from a data NACK.
                HalError::AcknowledgeCheckFailed(_) if probe => {
                    Error::NoAcknowledge(NoAcknowledge::Address)
                }
                _ => map_error(error),
            })
    }
}

impl embedded_hal::i2c::I2c<TenBitAddress> for EspI2cBus<'_> {
    fn transaction(
        &mut self,
        _address: TenBitAddress,
        _operations: &mut [Operation<'_>],
    ) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
}

/// Maps an esp-hal master error to the peripheral contract error.
fn map_error(error: HalError) -> Error {
    if let HalError::Timeout = error {
        return Error::Timeout;
    }

    match embedded_hal::i2c::Error::kind(&error) {
        ErrorKind::NoAcknowledge(source) => Error::NoAcknowledge(match source {
            embedded_hal::i2c::NoAcknowledgeSource::Address => NoAcknowledge::Address,
            embedded_hal::i2c::NoAcknowledgeSource::Data => NoAcknowledge::Data,
            _ => NoAcknowledge::Unknown,
        }),
        ErrorKind::ArbitrationLoss => Error::ArbitrationLoss,
        ErrorKind::Overrun | ErrorKind::Bus => Error::Bus,
        _ => Error::Other,
    }
}
