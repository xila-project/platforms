//! The serial flash of the QUADSPI peripheral, with a window that the processor
//! reads and runs in place.
//!
//! The peripheral has one mode at a time. It accepts no command in memory-mapped
//! mode. In indirect mode, a read of the window can stop the bus or change the
//! address of a command. Each operation on the flash thus closes the window, uses
//! the indirect mode and opens the window again. The memory protection unit refuses
//! each access to a closed window, also the speculative ones.
//!
//! The firmware and its interrupt handlers are in the internal flash, so they run
//! during an operation. A stored program does not run then: it is on the thread that
//! waits for the operation.

use embedded_storage::nor_flash::{ErrorType, NorFlash, ReadNorFlash};

use crate::{
    memory_protection,
    n25q128a::{Error, N25q128a, PAGE_SIZE},
};

/// The memory-mapped QUADSPI area.
const MEMORY: u32 = 0x9000_0000;

pub struct MappedFlash {
    flash: N25q128a,
    /// The window goes from this position to the end of the flash.
    window: u32,
    /// Base 2 logarithm of the size of the window.
    bits: u32,
}

impl MappedFlash {
    /// Maps the last `2^bits` bytes of the flash.
    ///
    /// Call [`memory_protection::initialize`] first.
    pub fn new(flash: N25q128a, bits: u32) -> Result<Self, Error> {
        // The limits of a region of the memory protection unit, and of the flash. The
        // window is then aligned to its size.
        assert!((5..=24).contains(&bits));
        let window = flash.capacity() as u32 - (1 << bits);
        let mut mapped = Self {
            flash,
            window,
            bits,
        };
        mapped.open()?;
        Ok(mapped)
    }

    /// Position of the window in the flash.
    pub fn window(&self) -> u32 {
        self.window
    }

    /// Address of the window for the processor.
    pub fn address(&self) -> usize {
        (MEMORY + self.window) as usize
    }

    fn open(&mut self) -> Result<(), Error> {
        self.flash.map()?;
        memory_protection::open_code_window(MEMORY + self.window, self.bits);
        Ok(())
    }

    /// Runs `operation` in indirect mode.
    ///
    /// After [`Error::Timeout`] the window stays closed, because the flash can still
    /// be busy: a program that continues causes a fault and does not run wrong bytes.
    /// The next operation that succeeds opens the window again.
    fn indirect(
        &mut self,
        operation: impl FnOnce(&mut N25q128a) -> Result<(), Error>,
    ) -> Result<(), Error> {
        memory_protection::close_code_window();
        let mut result = self.flash.unmap().and_then(|()| operation(&mut self.flash));
        if result != Err(Error::Timeout) {
            result = self.open().and(result);
        }
        if result == Err(Error::Timeout) {
            // The range that changed is not sure: drop every cached copy now.
            memory_protection::invalidate_caches();
        }
        result
    }

    /// Runs an operation that changes `from..to`, and drops the cached copies. A
    /// failed operation can also change the flash.
    fn change(
        &mut self,
        from: u32,
        to: u32,
        operation: impl FnOnce(&mut N25q128a) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let result = self.indirect(operation);
        let start = from.max(self.window);
        let end = to.min(self.flash.capacity() as u32);
        if start < end && result != Err(Error::Timeout) {
            memory_protection::invalidate_code((MEMORY + start) as usize, (end - start) as usize);
        }
        result
    }
}

impl ErrorType for MappedFlash {
    type Error = Error;
}

impl ReadNorFlash for MappedFlash {
    const READ_SIZE: usize = N25q128a::READ_SIZE;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Error> {
        self.indirect(|flash| flash.read(offset, bytes))
    }

    fn capacity(&self) -> usize {
        self.flash.capacity()
    }
}

impl NorFlash for MappedFlash {
    const WRITE_SIZE: usize = N25q128a::WRITE_SIZE;
    const ERASE_SIZE: usize = N25q128a::ERASE_SIZE;

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Error> {
        self.change(from, to, |flash| flash.erase(from, to))
    }

    fn write(&mut self, mut offset: u32, bytes: &[u8]) -> Result<(), Error> {
        for source in bytes.chunks(PAGE_SIZE as usize) {
            // The source can be a constant of a stored program, in the window.
            let mut page = [0; PAGE_SIZE as usize];
            let page = &mut page[..source.len()];
            page.copy_from_slice(source);
            let end = offset.saturating_add(page.len() as u32);
            self.change(offset, end, |flash| flash.write(offset, page))?;
            offset = end;
        }
        Ok(())
    }
}
