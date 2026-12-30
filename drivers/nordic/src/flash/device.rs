use core::cmp::min;
use core::task::Poll;
use embassy_nrf::Peri;
use embassy_nrf::nvmc::Nvmc;
use embassy_nrf::peripherals::NVMC;
use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectBlockDevice,
    MountOperations, Size,
    block_device::{ERASE, GET_BLOCK_COUNT, GET_BLOCK_SIZE},
    mount::MountCell,
};
use io_error::{Kind, Result};
use shared::AnyByLayout;

use super::logic::{
    FLASH_SIZE, PAGE_SIZE, WordAlignedWrite, can_program_without_erase, is_all_byte, merge_page,
    plan_word_aligned_write, validate_access_range, validate_partition_range,
};

struct FlashInner {
    nvmc: Nvmc<'static>,
    page_buffer: [u8; PAGE_SIZE],
}

fn write_nvmc_word_aligned(nvmc: &mut Nvmc<'static>, address: usize, data: &[u8]) -> Result<()> {
    match plan_word_aligned_write(address, data) {
        WordAlignedWrite::SingleWord { address, data } => {
            nvmc.write(address as u32, &data)
                .map_err(|_| Kind::InputOutput)?;
        }
        WordAlignedWrite::MultiWord { head, middle, tail } => {
            if let Some((addr, data)) = head {
                nvmc.write(addr as u32, &data)
                    .map_err(|_| Kind::InputOutput)?;
            }
            if let Some((addr, data)) = middle {
                nvmc.write(addr as u32, data)
                    .map_err(|_| Kind::InputOutput)?;
            }
            if let Some((addr, data)) = tail {
                nvmc.write(addr as u32, &data)
                    .map_err(|_| Kind::InputOutput)?;
            }
        }
    }
    Ok(())
}

/// Internal flash block device for Nordic nRF52840 backed by the NVMC controller.
///
/// Provides truthful rewritable disk semantics over raw NOR flash.
pub struct InternalFlashDevice {
    start_address: usize,
    length: usize,
    inner: MountCell<FlashInner>,
}

impl InternalFlashDevice {
    /// Create a new `InternalFlashDevice` for the given partition range.
    ///
    /// Both `start_address` and `length` must be multiples of the 4096-byte page size,
    /// and the range must reside within the chip's internal flash.
    pub fn new(nvmc: Peri<'static, NVMC>, start_address: usize, length: usize) -> Result<Self> {
        validate_partition_range(start_address, length, FLASH_SIZE)?;
        Ok(Self {
            start_address,
            length,
            inner: MountCell::new(FlashInner {
                nvmc: Nvmc::new(nvmc),
                page_buffer: [0xFFu8; PAGE_SIZE],
            }),
        })
    }
}

impl DirectBaseOperations for InternalFlashDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        absolute_position: Size,
    ) -> Poll<Result<usize>> {
        file_system::ready(|| {
            validate_access_range(absolute_position, buffer.len(), self.length)?;
            if buffer.is_empty() {
                return Ok(0);
            }
            let mut inner = self.inner.try_get()?;
            let flash_addr = (self.start_address as u64 + absolute_position) as u32;
            inner
                .nvmc
                .read(flash_addr, buffer)
                .map_err(|_| Kind::InputOutput)?;
            Ok(buffer.len())
        })
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &[u8],
        absolute_position: Size,
    ) -> Poll<Result<usize>> {
        file_system::ready(|| {
            validate_access_range(absolute_position, buffer.len(), self.length)?;
            if buffer.is_empty() {
                return Ok(0);
            }

            let mut inner_guard = self.inner.try_get()?;
            let FlashInner { nvmc, page_buffer } = &mut *inner_guard;
            let mut written = 0;
            let mut current_pos = absolute_position;
            let mut remaining = buffer.len();

            while remaining > 0 {
                let page_idx = (current_pos as usize) / PAGE_SIZE;
                let page_start_rel = page_idx * PAGE_SIZE;
                let offset_in_page = (current_pos as usize) - page_start_rel;
                let page_len = min(remaining, PAGE_SIZE - offset_in_page);
                let page_flash_addr = self.start_address + page_start_rel;
                let slice = &buffer[written..written + page_len];

                if offset_in_page == 0 && page_len == PAGE_SIZE {
                    nvmc.read(page_flash_addr as u32, page_buffer)
                        .map_err(|_| Kind::InputOutput)?;

                    if page_buffer == slice {
                        // Already identical; no-op.
                    } else if can_program_without_erase(page_buffer, slice) {
                        nvmc.write(page_flash_addr as u32, slice)
                            .map_err(|_| Kind::InputOutput)?;
                    } else {
                        nvmc.erase(page_flash_addr as u32, (page_flash_addr + PAGE_SIZE) as u32)
                            .map_err(|_| Kind::InputOutput)?;
                        if !is_all_byte(slice, 0xFF) {
                            nvmc.write(page_flash_addr as u32, slice)
                                .map_err(|_| Kind::InputOutput)?;
                        }
                    }
                } else {
                    nvmc.read(page_flash_addr as u32, page_buffer)
                        .map_err(|_| Kind::InputOutput)?;

                    let existing_target = &page_buffer[offset_in_page..offset_in_page + page_len];
                    if existing_target == slice {
                        // Already identical; no-op.
                    } else if can_program_without_erase(existing_target, slice) {
                        write_nvmc_word_aligned(nvmc, page_flash_addr + offset_in_page, slice)?;
                    } else {
                        merge_page(page_buffer, offset_in_page, slice);
                        nvmc.erase(page_flash_addr as u32, (page_flash_addr + PAGE_SIZE) as u32)
                            .map_err(|_| Kind::InputOutput)?;
                        nvmc.write(page_flash_addr as u32, page_buffer)
                            .map_err(|_| Kind::InputOutput)?;
                    }
                }

                written += page_len;
                current_pos += page_len as u64;
                remaining -= page_len;
            }

            Ok(buffer.len())
        })
    }

    fn flush(&self, _cx: &mut core::task::Context<'_>) -> Poll<Result<()>> {
        file_system::ready(|| {
            // Check that the resource is not busy.
            let _ = self.inner.try_get()?;
            Ok(())
        })
    }

    fn control(
        &self,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        file_system::ready(|| match command {
            ERASE::IDENTIFIER => {
                let range = ERASE::cast_input(input)?;
                let (position, size) = (range.position as usize, range.size as usize);
                validate_access_range(range.position, size, self.length)?;
                // Erasing part of a page would destroy the rest of it.
                if !position.is_multiple_of(PAGE_SIZE) || !size.is_multiple_of(PAGE_SIZE) {
                    return Err(Kind::InvalidArgument);
                }
                let start = (self.start_address + position) as u32;
                self.inner
                    .try_get()?
                    .nvmc
                    .erase(start, start + size as u32)
                    .map_err(|_| Kind::InputOutput)
            }
            GET_BLOCK_SIZE::IDENTIFIER => {
                *GET_BLOCK_SIZE::cast_output(output)? = PAGE_SIZE as u32;
                Ok(())
            }
            GET_BLOCK_COUNT::IDENTIFIER => {
                *GET_BLOCK_COUNT::cast_output(output)? = (self.length / PAGE_SIZE) as Size;
                Ok(())
            }
            _ => Err(Kind::Unsupported),
        })
    }
}

impl MountOperations for InternalFlashDevice {
    fn unmount(&self) -> Result<()> {
        self.inner.unmount()
    }
}

impl DirectBlockDevice for InternalFlashDevice {}
