use core::{
    cell::RefCell,
    task::{Context, Poll},
};

use embassy_sync::blocking_mutex::{Mutex, raw::CriticalSectionRawMutex};
use esp_hal::{Blocking, flash::Flash};
use xila::io_error::{Kind, Result};
use xila::{
    file_system::{
        self, ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectBlockDevice,
        MountOperations, Size,
        block_device::{ERASE, GET_BLOCK_COUNT, GET_BLOCK_SIZE},
    },
    shared::AnyByLayout,
};

use crate::StoragePartition;

const BLOCK: u32 = Flash::SECTOR_SIZE;

/// The flash driver reads and writes `u32` words.
const WORD: usize = size_of::<u32>();

// The flash driver needs its buffer in internal SRAM: the ROM flash routines
// suspend the cache, which makes PSRAM unavailable. Keep the transfer buffer on
// the internal SRAM stack and copy outside the driver call.
const TRANSFER_WORDS: usize = drivers_shared::root_file_system::CACHE_SIZE / WORD;

/// Views words as the bytes they hold in memory.
fn bytes_of(words: &mut [u32]) -> &mut [u8] {
    // SAFETY: `u8` has no alignment requirement and every bit pattern is a
    // valid `u8` and `u32`. The slice covers exactly the memory of `words`.
    unsafe { core::slice::from_raw_parts_mut(words.as_mut_ptr().cast(), size_of_val(words)) }
}

/// The board's storage partition as a block device.
pub(super) struct LittleFsPartition {
    flash: Mutex<CriticalSectionRawMutex, RefCell<Flash<'static, Blocking>>>,
    partition: StoragePartition,
}

impl LittleFsPartition {
    pub(super) fn new(storage: Flash<'static, Blocking>, partition: StoragePartition) -> Self {
        Self {
            flash: Mutex::new(RefCell::new(storage)),
            partition,
        }
    }

    fn address(&self, position: Size, length: Size) -> Result<u32> {
        let partition_length = Size::from(self.partition.length);
        if position > partition_length || length > partition_length - position {
            return Err(Kind::InvalidArgument);
        }
        Ok(self.partition.offset + position as u32)
    }
}

impl DirectBaseOperations for LittleFsPartition {
    fn read(&self, _: &mut Context<'_>, buffer: &mut [u8], position: Size) -> Poll<Result<usize>> {
        file_system::ready(|| {
            let address = self.address(position, buffer.len() as Size)?;
            if !((address as usize).is_multiple_of(WORD) && buffer.len().is_multiple_of(WORD)) {
                return Err(Kind::InputOutput);
            }
            self.flash.lock(|flash| -> Result<()> {
                let mut flash = flash.borrow_mut();
                let mut transfer = [0u32; TRANSFER_WORDS];
                for (index, chunk) in buffer.chunks_mut(TRANSFER_WORDS * WORD).enumerate() {
                    let offset = address + (index * TRANSFER_WORDS * WORD) as u32;
                    let words = &mut transfer[..chunk.len() / WORD];
                    flash.read(offset, words).map_err(|_| Kind::InputOutput)?;
                    chunk.copy_from_slice(bytes_of(words));
                }
                Ok(())
            })?;
            Ok(buffer.len())
        })
    }

    fn write(&self, _: &mut Context<'_>, buffer: &[u8], position: Size) -> Poll<Result<usize>> {
        file_system::ready(|| {
            let address = self.address(position, buffer.len() as Size)?;
            if !((address as usize).is_multiple_of(WORD) && buffer.len().is_multiple_of(WORD)) {
                return Err(Kind::InputOutput);
            }
            self.flash.lock(|flash| -> Result<()> {
                let mut flash = flash.borrow_mut();
                let mut transfer = [0u32; TRANSFER_WORDS];
                for (index, chunk) in buffer.chunks(TRANSFER_WORDS * WORD).enumerate() {
                    let offset = address + (index * TRANSFER_WORDS * WORD) as u32;
                    let words = &mut transfer[..chunk.len() / WORD];
                    bytes_of(words).copy_from_slice(chunk);
                    // SAFETY: `address` checked that the range is inside the
                    // storage partition, which holds no mapped code or data.
                    unsafe { flash.write(offset, words) }.map_err(|_| Kind::InputOutput)?;
                }
                Ok(())
            })?;
            Ok(buffer.len())
        })
    }

    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        file_system::ready(|| match command {
            GET_BLOCK_SIZE::IDENTIFIER => {
                *GET_BLOCK_SIZE::cast_output(output)? = BLOCK;
                Ok(())
            }
            GET_BLOCK_COUNT::IDENTIFIER => {
                *GET_BLOCK_COUNT::cast_output(output)? = Size::from(self.partition.length / BLOCK);
                Ok(())
            }
            ERASE::IDENTIFIER => {
                let range = ERASE::cast_input(input)?;
                let start = self.address(range.position, range.size)?;
                let end = start + range.size as u32;
                self.flash
                    // SAFETY: `address` checked that the range is inside the
                    // storage partition, which holds no mapped code or data.
                    .lock(|flash| unsafe { flash.borrow_mut().erase(start, end) })
                    .map_err(|_| Kind::InputOutput)
            }
            _ => Err(Kind::Unsupported),
        })
    }
}

impl MountOperations for LittleFsPartition {}
impl DirectBlockDevice for LittleFsPartition {}
