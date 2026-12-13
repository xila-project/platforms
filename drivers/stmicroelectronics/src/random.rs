//! Hardware random number generator (RNG) as a character device.

use core::{cmp::min, task::Poll};

use embassy_stm32::{Peri, pac, peripherals::RNG, rcc};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use file_system::{
    DirectBaseOperations, DirectCharacterDevice, MountOperations, Size, mount::MutexMountWrapper,
};
use io_error::{Kind, Result};

/// Reads of the status register before the wait for a word fails. A word takes
/// 40 periods of the 48 MHz clock, less than 200 periods of the core clock.
const ATTEMPTS: u32 = 10_000;

/// Waits for a word. It fails on a seed or clock error, and after [`ATTEMPTS`].
///
/// The driver of `embassy-stm32` is not used: it waits without a limit.
fn wait_for_word() -> Option<u32> {
    for _ in 0..ATTEMPTS {
        let status = pac::RNG.sr().read();
        // The latched flags and the current state.
        if status.seis() || status.ceis() || status.secs() || status.cecs() {
            break;
        }
        if status.drdy() {
            let word = pac::RNG.dr().read();
            // A seed error can come up during the read.
            let status = pac::RNG.sr().read();
            if status.seis() || status.secs() {
                break;
            }
            // Zero marks a seed error that the status does not show yet.
            return Some(word).filter(|word| *word != 0);
        }
    }
    None
}

/// Starts or restarts the generator and clears its errors.
fn restart() {
    pac::RNG.cr().modify(|register| register.set_rngen(false));
    pac::RNG.sr().modify(|register| {
        register.set_seis(false);
        register.set_ceis(false);
    });
    pac::RNG.cr().modify(|register| register.set_rngen(true));
    // The first word is discarded as a precaution.
    let _ = wait_for_word();
}

fn fill(buffer: &mut [u8]) -> Result<()> {
    for chunk in buffer.chunks_mut(4) {
        let Some(word) = wait_for_word() else {
            // The next read starts from a restarted generator.
            restart();
            return Err(Kind::InputOutput);
        };
        chunk.copy_from_slice(&word.to_ne_bytes()[..chunk.len()]);
    }
    Ok(())
}

/// Random device over the RNG peripheral.
///
/// The RNG needs its 48 MHz clock: without it, a read fails.
pub struct RandomDevice {
    inner: MutexMountWrapper<CriticalSectionRawMutex, Peri<'static, RNG>>,
}

impl RandomDevice {
    /// Maximum bytes of one read. It bounds the time that a read takes.
    pub const MAXIMUM_BATCH_SIZE: usize = 32;

    pub fn new(peripheral: Peri<'static, RNG>) -> Self {
        rcc::enable_and_reset::<RNG>();
        restart();
        Self {
            inner: MutexMountWrapper::new_mounted(peripheral),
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
            // The guard gives one reader at a time the peripheral.
            let _peripheral = self.inner.try_get()?;
            fill(&mut buffer[..count])?;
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
