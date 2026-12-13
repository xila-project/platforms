use core::task::{Context, Poll};

use embassy_rp::Peri;
use embassy_rp::flash::{Blocking, Flash};
use embassy_rp::peripherals::FLASH;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectBlockDevice,
    MountOperations, Size,
    block_device::{ERASE, GET_BLOCK_COUNT, GET_BLOCK_SIZE},
    mount::MutexMountWrapper,
};
use io_error::{Kind, Result};
use shared::AnyByLayout;

use super::logic::{ERASE_SIZE, access_offset, erase_range, partition_offset};

/// A partition of the QSPI flash as a block device for LittleFS.
///
/// A write programs the flash and does not erase it: the file system erases a
/// block with the `ERASE` command before it writes the block again. Each erase
/// and each program runs from RAM with interrupts off, because the flash
/// cannot execute code while it changes. A 4 KiB erase of a QSPI NOR flash
/// takes tens of milliseconds, and interrupts wait for it.
///
/// `FLASH_SIZE` is the size of the whole flash chip in bytes.
pub struct FlashPartitionDevice<const FLASH_SIZE: usize> {
    offset: u32,
    length: usize,
    flash: MutexMountWrapper<CriticalSectionRawMutex, Flash<'static, FLASH, Blocking, FLASH_SIZE>>,
}

impl<const FLASH_SIZE: usize> FlashPartitionDevice<FLASH_SIZE> {
    /// Create the device for the partition at the XIP `address`, `length`
    /// bytes long. Both must be multiples of 4 KiB, inside the flash.
    pub fn new(flash: Peri<'static, FLASH>, address: usize, length: usize) -> Result<Self> {
        Ok(Self {
            offset: partition_offset(address, length, FLASH_SIZE)?,
            length,
            flash: MutexMountWrapper::new_mounted(Flash::new_blocking(flash)),
        })
    }
}

impl<const FLASH_SIZE: usize> DirectBaseOperations for FlashPartitionDevice<FLASH_SIZE> {
    fn read(&self, _: &mut Context<'_>, buffer: &mut [u8], position: Size) -> Poll<Result<usize>> {
        file_system::ready(|| {
            let offset = access_offset(self.offset, self.length, position, buffer.len())?;
            self.flash
                .try_get()?
                .blocking_read(offset, buffer)
                .map_err(|_| Kind::InputOutput)?;
            Ok(buffer.len())
        })
    }

    fn write(&self, _: &mut Context<'_>, buffer: &[u8], position: Size) -> Poll<Result<usize>> {
        file_system::ready(|| {
            let offset = access_offset(self.offset, self.length, position, buffer.len())?;
            if buffer.is_empty() {
                return Ok(0);
            }
            self.flash
                .try_get()?
                .blocking_write(offset, buffer)
                .map_err(|_| Kind::InputOutput)?;
            Ok(buffer.len())
        })
    }

    fn flush(&self, _: &mut Context<'_>) -> Poll<Result<()>> {
        // Every write is complete when it returns.
        Poll::Ready(Ok(()))
    }

    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        file_system::ready(|| match command {
            ERASE::IDENTIFIER => {
                let range = ERASE::cast_input(input)?;
                let (start, end) =
                    erase_range(self.offset, self.length, range.position, range.size)?;
                if start == end {
                    return Ok(());
                }
                self.flash
                    .try_get()?
                    .blocking_erase(start, end)
                    .map_err(|_| Kind::InputOutput)
            }
            GET_BLOCK_SIZE::IDENTIFIER => {
                *GET_BLOCK_SIZE::cast_output(output)? = ERASE_SIZE as u32;
                Ok(())
            }
            GET_BLOCK_COUNT::IDENTIFIER => {
                *GET_BLOCK_COUNT::cast_output(output)? = (self.length / ERASE_SIZE) as Size;
                Ok(())
            }
            _ => Err(Kind::Unsupported),
        })
    }
}

impl<const FLASH_SIZE: usize> MountOperations for FlashPartitionDevice<FLASH_SIZE> {
    fn unmount(&self) -> Result<()> {
        self.flash.unmount()
    }
}

impl<const FLASH_SIZE: usize> DirectBlockDevice for FlashPartitionDevice<FLASH_SIZE> {}
