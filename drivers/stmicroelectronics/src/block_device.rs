//! Block device over a NOR flash, for LittleFS.
//!
//! A write programs the flash: it can only clear bits. The caller erases a block
//! with the `ERASE` control command before it writes the block, as LittleFS does.

use core::task::{Context, Poll};

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embedded_storage::nor_flash::NorFlash;
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectBlockDevice,
    MountOperations, Size,
    block_device::{ERASE, GET_BLOCK_COUNT, GET_BLOCK_SIZE},
    mount::MutexMountWrapper,
};
use io_error::{Kind, Result};
use shared::AnyByLayout;

/// A whole NOR flash as a block device. A block is one erase unit.
pub struct NorFlashDevice<F> {
    capacity: u64,
    flash: MutexMountWrapper<CriticalSectionRawMutex, F>,
}

impl<F: NorFlash + Send> NorFlashDevice<F> {
    pub fn new(flash: F) -> Self {
        Self {
            capacity: flash.capacity() as u64,
            flash: MutexMountWrapper::new_mounted(flash),
        }
    }

    /// Returns the offset of an access of `length` bytes at `position`, when the
    /// access is inside the flash.
    fn offset(&self, position: Size, length: u64) -> Result<u32> {
        match position.checked_add(length) {
            Some(end) if end <= self.capacity => Ok(position as u32),
            _ => Err(Kind::InvalidArgument),
        }
    }
}

impl<F: NorFlash + Send> DirectBaseOperations for NorFlashDevice<F> {
    fn read(
        &self,
        _context: &mut Context<'_>,
        buffer: &mut [u8],
        absolute_position: Size,
    ) -> Poll<Result<usize>> {
        file_system::ready(|| {
            let offset = self.offset(absolute_position, buffer.len() as u64)?;
            self.flash
                .try_get()?
                .read(offset, buffer)
                .map_err(|_| Kind::InputOutput)?;
            Ok(buffer.len())
        })
    }

    fn write(
        &self,
        _context: &mut Context<'_>,
        buffer: &[u8],
        absolute_position: Size,
    ) -> Poll<Result<usize>> {
        file_system::ready(|| {
            let offset = self.offset(absolute_position, buffer.len() as u64)?;
            self.flash
                .try_get()?
                .write(offset, buffer)
                .map_err(|_| Kind::InputOutput)?;
            Ok(buffer.len())
        })
    }

    fn control(
        &self,
        _context: &mut Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        file_system::ready(|| match command {
            ERASE::IDENTIFIER => {
                let range = ERASE::cast_input(input)?;
                let start = self.offset(range.position, range.size)?;
                let erase_size = F::ERASE_SIZE as u64;
                // Erasing part of a block would destroy the rest of it.
                if !range.position.is_multiple_of(erase_size)
                    || !range.size.is_multiple_of(erase_size)
                {
                    return Err(Kind::InvalidArgument);
                }
                self.flash
                    .try_get()?
                    .erase(start, start + range.size as u32)
                    .map_err(|_| Kind::InputOutput)
            }
            GET_BLOCK_SIZE::IDENTIFIER => {
                *GET_BLOCK_SIZE::cast_output(output)? = F::ERASE_SIZE as u32;
                Ok(())
            }
            GET_BLOCK_COUNT::IDENTIFIER => {
                *GET_BLOCK_COUNT::cast_output(output)? = self.capacity / F::ERASE_SIZE as u64;
                Ok(())
            }
            _ => Err(Kind::Unsupported),
        })
    }
}

impl<F: NorFlash + Send> MountOperations for NorFlashDevice<F> {
    fn unmount(&self) -> Result<()> {
        self.flash.unmount()
    }
}

impl<F: NorFlash + Send> DirectBlockDevice for NorFlashDevice<F> {}

#[cfg(all(test, not(target_os = "none")))]
mod tests {
    use super::*;
    use core::task::Waker;
    use embedded_storage::nor_flash::{ErrorType, NorFlashError, NorFlashErrorKind, ReadNorFlash};
    use file_system::block_device::EraseRange;

    /// Two blocks of 16 bytes of RAM with the behaviour of a NOR flash.
    struct RamFlash([u8; 32]);

    #[derive(Debug)]
    struct RamError;

    impl NorFlashError for RamError {
        fn kind(&self) -> NorFlashErrorKind {
            NorFlashErrorKind::Other
        }
    }

    impl ErrorType for RamFlash {
        type Error = RamError;
    }

    impl ReadNorFlash for RamFlash {
        const READ_SIZE: usize = 1;

        fn read(&mut self, offset: u32, bytes: &mut [u8]) -> core::result::Result<(), RamError> {
            bytes.copy_from_slice(&self.0[offset as usize..][..bytes.len()]);
            Ok(())
        }

        fn capacity(&self) -> usize {
            self.0.len()
        }
    }

    impl NorFlash for RamFlash {
        const WRITE_SIZE: usize = 1;
        const ERASE_SIZE: usize = 16;

        fn erase(&mut self, from: u32, to: u32) -> core::result::Result<(), RamError> {
            self.0[from as usize..to as usize].fill(0xFF);
            Ok(())
        }

        fn write(&mut self, offset: u32, bytes: &[u8]) -> core::result::Result<(), RamError> {
            for (byte, value) in self.0[offset as usize..].iter_mut().zip(bytes) {
                *byte &= value;
            }
            Ok(())
        }
    }

    fn erase(device: &NorFlashDevice<RamFlash>, position: Size, size: Size) -> Result<()> {
        let range = EraseRange { position, size };
        let mut unused = 0_u8;
        match device.control(
            &mut Context::from_waker(Waker::noop()),
            ERASE::IDENTIFIER,
            AnyByLayout::from(&range),
            AnyByLayout::from_mutable(&mut unused),
        ) {
            Poll::Ready(result) => result,
            Poll::Pending => panic!("the flash never waits"),
        }
    }

    #[test]
    fn erases_whole_blocks_then_programs() {
        let device = NorFlashDevice::new(RamFlash([0; 32]));
        let mut context = Context::from_waker(Waker::noop());

        assert_eq!(erase(&device, 16, 16), Ok(()));
        assert_eq!(erase(&device, 8, 16), Err(Kind::InvalidArgument));
        assert_eq!(erase(&device, 16, 32), Err(Kind::InvalidArgument));
        assert_eq!(device.write(&mut context, b"xila", 18), Poll::Ready(Ok(4)));
        let mut buffer = [0; 8];
        assert_eq!(
            device.read(&mut context, &mut buffer, 16),
            Poll::Ready(Ok(8))
        );
        assert_eq!(&buffer, b"\xff\xffxila\xff\xff");
        assert_eq!(
            device.read(&mut context, &mut buffer, 28),
            Poll::Ready(Err(Kind::InvalidArgument))
        );
        assert_eq!(
            device.write(&mut context, b"x", u64::MAX),
            Poll::Ready(Err(Kind::InvalidArgument))
        );
    }
}
