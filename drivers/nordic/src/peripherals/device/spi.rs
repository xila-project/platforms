use embassy_embedded_hal::SetConfig;
use embassy_nrf::{
    gpio::Output,
    spim::{self, Spim},
};
use embassy_time::{Duration, block_for};
use embedded_hal::spi::Operation;
use peripherals::spi::{
    BitOrder, ChipSelect, DeviceConfig, Mode, Segment, SpiController, SpiError, SpiReservation,
};
use shared::{TryMutex, TryMutexGuard};

use super::super::logic::{
    SPI_FREQUENCIES_HZ, spi_frequency, validate_spi_operation, validate_spi_word_size,
};

// Copy writes in small chunks so flash can be a source for EasyDMA.
const COPY_LENGTH: usize = 64;
const FREQUENCIES: [spim::Frequency; SPI_FREQUENCIES_HZ.len()] = [
    spim::Frequency::K125,
    spim::Frequency::K250,
    spim::Frequency::K500,
    spim::Frequency::M1,
    spim::Frequency::M2,
    spim::Frequency::M4,
    spim::Frequency::M8,
];

struct Bus<const N: usize> {
    driver: Spim<'static>,
    chip_selects: [Output<'static>; N],
}

/// SPI controller with active-low chip selects, indexed by array position.
pub struct NordicSpi<const N: usize>(TryMutex<Bus<N>>);

impl<const N: usize> NordicSpi<N> {
    pub fn new(driver: Spim<'static>, mut chip_selects: [Output<'static>; N]) -> Self {
        for chip_select in &mut chip_selects {
            chip_select.set_high();
        }
        Self(TryMutex::new(Bus {
            driver,
            chip_selects,
        }))
    }
}

impl<const N: usize> SpiController for NordicSpi<N> {
    type Reservation<'a> = NordicSpiReservation<'a, N>;

    fn reserve(&self) -> Result<Self::Reservation<'_>, SpiError> {
        Ok(NordicSpiReservation(
            self.0.try_lock().ok_or(SpiError::Busy)?,
        ))
    }
}

pub struct NordicSpiReservation<'a, const N: usize>(TryMutexGuard<'a, Bus<N>>);

impl<const N: usize> SpiReservation for NordicSpiReservation<'_, N> {
    fn transaction<'s, I>(
        &mut self,
        chip_select: ChipSelect,
        configuration: DeviceConfig,
        segments: I,
    ) -> Result<(), SpiError>
    where
        I: IntoIterator<Item = Segment<'s>>,
    {
        let Bus {
            driver,
            chip_selects,
        } = &mut *self.0;
        let output = chip_selects
            .get_mut(usize::from(chip_select.index()))
            .ok_or(SpiError::InvalidChipSelect)?;
        let selected = Selection(output);
        validate_spi_word_size(configuration.bits_per_word)?;
        let frequency = spi_frequency(configuration.frequency_hz)?;

        let mut hardware = spim::Config::default();
        hardware.mode = match configuration.mode {
            Mode::Mode0 => spim::MODE_0,
            Mode::Mode1 => spim::MODE_1,
            Mode::Mode2 => spim::MODE_2,
            Mode::Mode3 => spim::MODE_3,
        };
        hardware.bit_order = match configuration.bit_order {
            BitOrder::MsbFirst => spim::BitOrder::MsbFirst,
            BitOrder::LsbFirst => spim::BitOrder::LsbFirst,
        };

        for segment in segments {
            validate_spi_word_size(segment.bits_per_word.unwrap_or(configuration.bits_per_word))?;
            validate_spi_operation(&segment.operation)?;
            let frequency = match segment.frequency_hz {
                Some(limit) => spi_frequency(limit)?,
                None => frequency,
            };
            hardware.frequency = FREQUENCIES[frequency];
            driver
                .set_config(&hardware)
                .map_err(|()| SpiError::Unsupported)?;
            selected.0.set_low();
            transfer(driver, segment.operation).map_err(|_| SpiError::Unsupported)?;
            if segment.cs_change {
                selected.0.set_high();
            }
        }
        Ok(())
    }
}

struct Selection<'a>(&'a mut Output<'static>);

impl Drop for Selection<'_> {
    fn drop(&mut self) {
        self.0.set_high();
    }
}

fn transfer(driver: &mut Spim<'_>, operation: Operation<'_, u8>) -> Result<(), spim::Error> {
    let mut scratch = [0; COPY_LENGTH];
    match operation {
        Operation::Read(read) => driver.blocking_read(read),
        Operation::Write(write) => write.chunks(COPY_LENGTH).try_for_each(|chunk| {
            let buffer = &mut scratch[..chunk.len()];
            buffer.copy_from_slice(chunk);
            driver.blocking_write_from_ram(buffer)
        }),
        Operation::Transfer(read, write) => read
            .chunks_mut(COPY_LENGTH)
            .zip(write.chunks(COPY_LENGTH))
            .try_for_each(|(read, write)| {
                let buffer = &mut scratch[..write.len()];
                buffer.copy_from_slice(write);
                driver.blocking_transfer_from_ram(read, buffer)
            }),
        Operation::TransferInPlace(buffer) => driver.blocking_transfer_in_place(buffer),
        Operation::DelayNs(nanoseconds) => {
            if nanoseconds != 0 {
                // Add one RTC tick to account for the part of the current tick already elapsed.
                block_for(Duration::from_nanos(u64::from(nanoseconds)) + Duration::from_ticks(1));
            }
            Ok(())
        }
    }
}
