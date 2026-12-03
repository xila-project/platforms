use embassy_embedded_hal::SetConfig;
use embassy_nrf::twim::{self, Twim};
use embedded_hal::i2c::{ErrorType, I2c, Operation, SevenBitAddress, TenBitAddress};
use peripherals::i2c::{BusConfig, Capabilities, Error, I2cController, NoAcknowledge};

use super::{
    super::logic::{I2C_MAX_FREQUENCY_HZ, I2cFrequency, i2c_frequency, validate_i2c},
    Exclusive, Lease,
};

/// Seven-bit I2C controller. The TWIM driver owns the board's transmit scratch buffer.
pub struct NordicI2c(Exclusive<Twim<'static>>);

impl NordicI2c {
    pub fn new(bus: Twim<'static>) -> Self {
        Self(Exclusive::new(bus))
    }
}

impl I2cController for NordicI2c {
    type Bus<'a> = NordicI2cBus<'a>;

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            ten_bit: false,
            max_frequency_hz: I2C_MAX_FREQUENCY_HZ,
        }
    }

    fn open(&self, configuration: BusConfig) -> Result<Self::Bus<'_>, Error> {
        let frequency = match i2c_frequency(configuration.frequency_hz)? {
            I2cFrequency::Kilohertz100 => twim::Frequency::K100,
            I2cFrequency::Kilohertz250 => twim::Frequency::K250,
            // Nordic anomaly 219 gives this value for Fast-mode timing.
            I2cFrequency::Kilohertz390 => twim::Frequency::from_bits(0x0620_0000),
        };
        let mut bus = self.0.take().ok_or(Error::Busy)?;
        let mut configuration = twim::Config::default();
        configuration.frequency = frequency;
        bus.set_config(&configuration)
            .map_err(|()| Error::Unsupported)?;
        Ok(NordicI2cBus(bus))
    }
}

pub struct NordicI2cBus<'a>(Lease<'a, Twim<'static>>);

impl ErrorType for NordicI2cBus<'_> {
    type Error = Error;
}

impl I2c<SevenBitAddress> for NordicI2cBus<'_> {
    fn transaction(
        &mut self,
        address: SevenBitAddress,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Error> {
        validate_i2c(address, operations)?;

        // An empty read has no data phase. In particular, do not check a DMA
        // receive count left by the preceding transfer.
        if matches!(operations, [Operation::Read(buffer)] if buffer.is_empty()) {
            return Ok(());
        }
        self.0
            .blocking_transaction(address, operations)
            .map_err(map_error)
    }
}

impl I2c<TenBitAddress> for NordicI2cBus<'_> {
    fn transaction(&mut self, _: TenBitAddress, _: &mut [Operation<'_>]) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
}

fn map_error(error: twim::Error) -> Error {
    match error {
        twim::Error::AddressNack => Error::NoAcknowledge(NoAcknowledge::Address),
        twim::Error::DataNack => Error::NoAcknowledge(NoAcknowledge::Data),
        twim::Error::Timeout => Error::Timeout,
        twim::Error::Overrun | twim::Error::Receive | twim::Error::Transmit => Error::Bus,
        twim::Error::TxBufferTooLong
        | twim::Error::RxBufferTooLong
        | twim::Error::RAMBufferTooSmall => Error::Unsupported,
        _ => Error::Other,
    }
}
