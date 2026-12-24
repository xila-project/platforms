//! Two parts of one NOR flash, each with one owner.

use alloc::boxed::Box;

use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use embedded_storage::nor_flash::{
    ErrorType, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash,
};

/// A part of a NOR flash. It cannot reach the bytes of another part.
///
/// The lock does not mask the interrupts during an erase.
pub struct Partition<F: 'static> {
    flash: &'static Mutex<CriticalSectionRawMutex, F>,
    start: u32,
    length: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The access is outside the partition.
    OutOfBounds,
    /// The other partition uses the flash.
    Busy,
    /// The flash reported an error.
    Flash(NorFlashErrorKind),
}

impl NorFlashError for Error {
    fn kind(&self) -> NorFlashErrorKind {
        match self {
            Self::OutOfBounds => NorFlashErrorKind::OutOfBounds,
            Self::Busy => NorFlashErrorKind::Other,
            Self::Flash(kind) => *kind,
        }
    }
}

/// Splits `flash` at `boundary` into the part before it and the part after it.
///
/// # Panics
///
/// `boundary` is not at an erase unit inside the flash.
pub fn split<F: NorFlash>(flash: F, boundary: u32) -> (Partition<F>, Partition<F>) {
    let capacity = flash.capacity() as u32;
    assert!(boundary <= capacity && boundary.is_multiple_of(F::ERASE_SIZE as u32));
    let flash: &'static _ = Box::leak(Box::new(Mutex::new(flash)));
    let part = |start, end| Partition {
        flash,
        start,
        length: end - start,
    };
    (part(0, boundary), part(boundary, capacity))
}

impl<F: NorFlash> Partition<F> {
    /// Gives `operation` the flash and the position of `offset` in the flash.
    fn access(
        &self,
        offset: u32,
        length: usize,
        operation: impl FnOnce(&mut F, u32) -> Result<(), F::Error>,
    ) -> Result<(), Error> {
        if offset > self.length || length > (self.length - offset) as usize {
            return Err(Error::OutOfBounds);
        }
        let mut flash = self.flash.try_lock().map_err(|_| Error::Busy)?;
        operation(&mut flash, self.start + offset).map_err(|error| Error::Flash(error.kind()))
    }
}

impl<F: 'static> ErrorType for Partition<F> {
    type Error = Error;
}

impl<F: NorFlash> ReadNorFlash for Partition<F> {
    const READ_SIZE: usize = F::READ_SIZE;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Error> {
        self.access(offset, bytes.len(), |flash, start| flash.read(start, bytes))
    }

    fn capacity(&self) -> usize {
        self.length as usize
    }
}

impl<F: NorFlash> NorFlash for Partition<F> {
    const WRITE_SIZE: usize = F::WRITE_SIZE;
    const ERASE_SIZE: usize = F::ERASE_SIZE;

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Error> {
        let length = to.checked_sub(from).ok_or(Error::OutOfBounds)?;
        self.access(from, length as usize, |flash, start| {
            flash.erase(start, start + length)
        })
    }

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Error> {
        self.access(offset, bytes.len(), |flash, start| {
            flash.write(start, bytes)
        })
    }
}
