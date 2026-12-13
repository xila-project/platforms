//! Hardware random number generator (RNG) as a character device.

use core::{cmp::min, task::Poll};

use embassy_stm32::{Peri, bind_interrupts, peripherals::RNG, rng};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use file_system::{
    DirectBaseOperations, DirectCharacterDevice, MountOperations, Size, mount::MutexMountWrapper,
};
use io_error::{Kind, Result};

bind_interrupts!(struct Interrupts {
    RNG => rng::InterruptHandler<RNG>;
});

/// Random device over the RNG peripheral.
///
/// The RNG needs its 48 MHz clock: without it, a read never returns.
pub struct RandomDevice {
    inner: MutexMountWrapper<CriticalSectionRawMutex, rng::Rng<'static, RNG>>,
}

impl RandomDevice {
    /// Maximum bytes of one read. It bounds the time that a read takes.
    pub const MAXIMUM_BATCH_SIZE: usize = 32;

    pub fn new(peripheral: Peri<'static, RNG>) -> Self {
        Self {
            inner: MutexMountWrapper::new_mounted(rng::Rng::new(peripheral, Interrupts)),
        }
    }
}

impl DirectBaseOperations for RandomDevice {
    fn read(
        &self,
        _context: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        _position: Size,
    ) -> Poll<Result<usize>> {
        file_system::ready(|| {
            if buffer.is_empty() {
                return Ok(0);
            }
            let count = min(buffer.len(), Self::MAXIMUM_BATCH_SIZE);
            self.inner.try_get()?.fill_bytes(&mut buffer[..count]);
            Ok(count)
        })
    }

    fn write(
        &self,
        _context: &mut core::task::Context<'_>,
        _buffer: &[u8],
        _position: Size,
    ) -> Poll<Result<usize>> {
        file_system::ready(|| Err(Kind::Unsupported))
    }

    fn set_position(&self, _position: Size, _new_position: &file_system::Position) -> Result<Size> {
        Err(Kind::Unsupported)
    }
}

impl MountOperations for RandomDevice {
    fn unmount(&self) -> Result<()> {
        self.inner.unmount()
    }
}

impl DirectCharacterDevice for RandomDevice {}
