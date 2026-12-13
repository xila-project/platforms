//! The true random number generator (TRNG) of the RP2350 as a character
//! device.
//!
//! The TRNG samples a ring oscillator. The driver keeps the health checks of
//! the peripheral on (autocorrelation, CRNGT and the von Neumann balancer):
//! a block that fails them is generated again.

use core::cmp::min;
use core::task::Poll;
use embassy_rp::Peri;
use embassy_rp::peripherals::TRNG;
use embassy_rp::trng::{self, Trng};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use file_system::{
    DirectBaseOperations, DirectCharacterDevice, MountOperations, Size, mount::MutexMountWrapper,
};
use io_error::{Kind, Result};

embassy_rp::bind_interrupts!(struct Irqs {
    TRNG_IRQ => trng::InterruptHandler<TRNG>;
});

struct RandomInner {
    generator: Trng<'static, TRNG>,
}

/// Hardware random number generator character device of the RP2350.
pub struct RandomDevice {
    inner: MutexMountWrapper<CriticalSectionRawMutex, RandomInner>,
}

impl RandomDevice {
    /// Maximum bytes generated in one read: two blocks of 192 bits of the
    /// TRNG. A read blocks the executor while the TRNG works.
    pub const MAX_BATCH_SIZE: usize = 48;

    /// Create a new `RandomDevice` from the TRNG peripheral, with the health
    /// checks of the peripheral on.
    pub fn new(peripheral: Peri<'static, TRNG>) -> Self {
        Self {
            inner: MutexMountWrapper::new_mounted(RandomInner {
                generator: Trng::new(peripheral, Irqs, trng::Config::default()),
            }),
        }
    }
}

impl DirectBaseOperations for RandomDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        _position: Size,
    ) -> Poll<Result<usize>> {
        file_system::ready(|| {
            if buffer.is_empty() {
                return Ok(0);
            }
            let mut inner = self.inner.try_get()?;
            let to_read = min(buffer.len(), Self::MAX_BATCH_SIZE);
            inner.generator.blocking_fill_bytes(&mut buffer[..to_read]);
            Ok(to_read)
        })
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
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
