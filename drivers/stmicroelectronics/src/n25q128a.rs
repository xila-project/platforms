//! Micron N25Q128A serial NOR flash on the QUADSPI peripheral, in indirect
//! mode. The data transfers use four lines.

use embassy_stm32::{
    mode::Blocking,
    peripherals::QUADSPI,
    qspi::{
        Config, Qspi, TransferConfig,
        enums::{
            AddressSize, ChipSelectHighTime, DummyCycles, MemorySize, QspiWidth, SampleShifting,
        },
    },
};
use embassy_time::{Duration, Instant};
use embedded_storage::nor_flash::{
    ErrorType, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash,
};

/// 16 MiB.
const CAPACITY: u32 = 16 * 1024 * 1024;
pub(crate) const PAGE_SIZE: u32 = 256;
const SUBSECTOR_SIZE: u32 = 4096;
/// The longest subsector erase of the data sheet is 800 ms.
const TIMEOUT: Duration = Duration::from_secs(3);

mod command {
    pub const RESET_ENABLE: u8 = 0x66;
    pub const RESET: u8 = 0x99;
    pub const READ_IDENTIFICATION: u8 = 0x9F;
    pub const READ_STATUS: u8 = 0x05;
    pub const READ_FLAG_STATUS: u8 = 0x70;
    pub const CLEAR_FLAG_STATUS: u8 = 0x50;
    pub const WRITE_ENABLE: u8 = 0x06;
    pub const QUAD_OUTPUT_READ: u8 = 0x6B;
    pub const QUAD_INPUT_PROGRAM: u8 = 0x32;
    pub const SUBSECTOR_ERASE: u8 = 0x20;
}

/// Bit 0 of the status register: a program or an erase runs.
const BUSY: u8 = 0x01;
/// Bits 5 and 4 of the flag status register: the erase or the program failed.
const FAILURE: u8 = 0x30;

/// Settings of the QUADSPI peripheral for this flash.
///
/// `prescaler` divides the peripheral clock by `prescaler + 1`. The result must
/// not exceed 108 MHz.
pub fn configuration(prescaler: u8) -> Config {
    let mut configuration = Config::default();
    configuration.memory_size = MemorySize::_16MiB;
    configuration.address_size = AddressSize::_24bit;
    configuration.prescaler = prescaler;
    configuration.cs_high_time = ChipSelectHighTime::_6Cycle;
    configuration.sample_shifting = SampleShifting::HalfCycle;
    configuration
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The identification is not the one of a 16 MiB flash.
    Identification([u8; 3]),
    /// A program or an erase failed.
    Failure,
    /// The flash stayed busy.
    Timeout,
    /// The access is outside the flash, or an erase is not aligned.
    OutOfBounds,
}

impl NorFlashError for Error {
    fn kind(&self) -> NorFlashErrorKind {
        match self {
            Self::OutOfBounds => NorFlashErrorKind::OutOfBounds,
            _ => NorFlashErrorKind::Other,
        }
    }
}

pub struct N25q128a {
    qspi: Qspi<'static, QUADSPI, Blocking>,
}

impl N25q128a {
    /// Resets the flash and checks its identification.
    ///
    /// Start the time driver before this call.
    pub fn new(qspi: Qspi<'static, QUADSPI, Blocking>) -> Result<Self, Error> {
        let mut flash = Self { qspi };
        // A microcontroller reset does not reset the flash.
        flash.command(command::RESET_ENABLE);
        flash.command(command::RESET);
        // The flash ignores commands while it recovers from the reset.
        embassy_time::block_for(Duration::from_millis(1));
        // A reset during an erase takes the time of the erase.
        flash.wait_until_ready()?;
        let mut identification = [0; 3];
        flash.qspi.blocking_read(
            &mut identification,
            transfer(command::READ_IDENTIFICATION, None, QspiWidth::SING),
        );
        // Manufacturer, memory type and capacity (2^24 bytes).
        if identification[2] != 0x18 {
            return Err(Error::Identification(identification));
        }
        Ok(flash)
    }

    fn command(&mut self, instruction: u8) {
        self.qspi
            .blocking_command(transfer(instruction, None, QspiWidth::NONE));
    }

    fn read_register(&mut self, instruction: u8) -> u8 {
        let mut value = [0];
        self.qspi
            .blocking_read(&mut value, transfer(instruction, None, QspiWidth::SING));
        value[0]
    }

    fn wait_until_ready(&mut self) -> Result<(), Error> {
        let deadline = Instant::now() + TIMEOUT;
        while self.read_register(command::READ_STATUS) & BUSY != 0 {
            if Instant::now() > deadline {
                return Err(Error::Timeout);
            }
        }
        Ok(())
    }

    /// Waits for the end of a program or an erase and reads its result.
    fn finish(&mut self) -> Result<(), Error> {
        self.wait_until_ready()?;
        if self.read_register(command::READ_FLAG_STATUS) & FAILURE != 0 {
            self.command(command::CLEAR_FLAG_STATUS);
            return Err(Error::Failure);
        }
        Ok(())
    }
}

#[cfg(feature = "code_store")]
impl N25q128a {
    /// Shows the flash in the memory-mapped QUADSPI area. No command works until
    /// [`Self::unmap`].
    pub(crate) fn map(&mut self) -> Result<(), Error> {
        // A busy flash does not answer reads with its data.
        self.wait_until_ready()?;
        // The read of the status can leave extra data in the queue of the peripheral.
        // The peripheral then stays busy and ignores the change of the mode.
        self.abort()?;
        // After an address with both low bits set, the first mapped read can give
        // wrong data. Clear the address (erratum 2.4.3 of ES0290). The last command is
        // the status read, which has no address: this write starts nothing. The
        // timeout counter stays off (erratum 2.4.4).
        embassy_stm32::pac::QUADSPI
            .ar()
            .write(|register| register.set_address(0));
        let mut read = transfer(command::QUAD_OUTPUT_READ, Some(0), QspiWidth::QUAD);
        read.dummy = DummyCycles::_8;
        self.qspi.enable_memory_map(&read);
        Ok(())
    }

    /// Stops the memory-mapped mode and waits for the flash.
    pub(crate) fn unmap(&mut self) -> Result<(), Error> {
        // The peripheral is busy from the first mapped read.
        self.abort()?;
        // An operation that reached its time limit can still run. This first command
        // also takes the dummy cycles that the Renode model keeps from the mapped mode.
        self.wait_until_ready()
    }

    /// Stops the transfer of a busy peripheral and empties its queue.
    fn abort(&mut self) -> Result<(), Error> {
        let registers = embassy_stm32::pac::QUADSPI;
        // Do not abort an idle peripheral, and do not wait for the abort bit: only the
        // busy bit is sure to show the end.
        if registers.sr().read().busy() {
            registers.cr().modify(|register| register.set_abort(true));
            let deadline = Instant::now() + TIMEOUT;
            while registers.sr().read().busy() {
                if Instant::now() > deadline {
                    return Err(Error::Timeout);
                }
            }
        }
        Ok(())
    }
}

fn transfer(instruction: u8, address: Option<u32>, data_width: QspiWidth) -> TransferConfig {
    TransferConfig {
        iwidth: QspiWidth::SING,
        awidth: if address.is_some() {
            QspiWidth::SING
        } else {
            QspiWidth::NONE
        },
        dwidth: data_width,
        instruction,
        address,
        dummy: DummyCycles::_0,
    }
}

fn check(offset: u32, length: usize) -> Result<(), Error> {
    match u32::try_from(length)
        .ok()
        .and_then(|length| offset.checked_add(length))
    {
        Some(end) if end <= CAPACITY => Ok(()),
        _ => Err(Error::OutOfBounds),
    }
}

impl ErrorType for N25q128a {
    type Error = Error;
}

impl ReadNorFlash for N25q128a {
    const READ_SIZE: usize = 1;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Error> {
        check(offset, bytes.len())?;
        if !bytes.is_empty() {
            let mut read = transfer(command::QUAD_OUTPUT_READ, Some(offset), QspiWidth::QUAD);
            read.dummy = DummyCycles::_8;
            self.qspi.blocking_read(bytes, read);
        }
        Ok(())
    }

    fn capacity(&self) -> usize {
        CAPACITY as usize
    }
}

impl NorFlash for N25q128a {
    const WRITE_SIZE: usize = 1;
    const ERASE_SIZE: usize = SUBSECTOR_SIZE as usize;

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Error> {
        if from > to || !from.is_multiple_of(SUBSECTOR_SIZE) || !to.is_multiple_of(SUBSECTOR_SIZE) {
            return Err(Error::OutOfBounds);
        }
        check(from, (to - from) as usize)?;
        for address in (from..to).step_by(SUBSECTOR_SIZE as usize) {
            self.command(command::WRITE_ENABLE);
            self.qspi.blocking_command(transfer(
                command::SUBSECTOR_ERASE,
                Some(address),
                QspiWidth::NONE,
            ));
            self.finish()?;
        }
        Ok(())
    }

    fn write(&mut self, mut offset: u32, mut bytes: &[u8]) -> Result<(), Error> {
        check(offset, bytes.len())?;
        while !bytes.is_empty() {
            // A program must not cross a page boundary.
            let count = bytes.len().min((PAGE_SIZE - offset % PAGE_SIZE) as usize);
            let (page, rest) = bytes.split_at(count);
            self.command(command::WRITE_ENABLE);
            self.qspi.blocking_write(
                page,
                transfer(command::QUAD_INPUT_PROGRAM, Some(offset), QspiWidth::QUAD),
            );
            self.finish()?;
            offset += count as u32;
            bytes = rest;
        }
        Ok(())
    }
}
