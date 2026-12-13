//! Address arithmetic of the flash partition, without hardware access.

use io_error::Kind;

/// The address of the first flash byte in the execute-in-place (XIP) window.
pub const XIP_BASE: usize = 0x1000_0000;

/// The smallest erasable unit of the flash, and the block size of the
/// partition.
pub const ERASE_SIZE: usize = 4096;

/// Converts a partition, given by its XIP address and its length, to its
/// offset from the start of the flash.
///
/// Both must be multiples of [`ERASE_SIZE`], the length must not be zero and
/// the partition must lie inside `flash_size` bytes of flash.
pub fn partition_offset(address: usize, length: usize, flash_size: usize) -> Result<u32, Kind> {
    let offset = address.checked_sub(XIP_BASE).ok_or(Kind::InvalidArgument)?;
    if length == 0 || !offset.is_multiple_of(ERASE_SIZE) || !length.is_multiple_of(ERASE_SIZE) {
        return Err(Kind::InvalidArgument);
    }
    let end = offset.checked_add(length).ok_or(Kind::InvalidArgument)?;
    if end > flash_size {
        return Err(Kind::InvalidArgument);
    }
    u32::try_from(offset).map_err(|_| Kind::InvalidArgument)
}

/// The flash offset of an access of `length` bytes at `position` in a
/// partition. The whole access must lie inside the partition.
pub fn access_offset(
    partition_offset: u32,
    partition_length: usize,
    position: u64,
    length: usize,
) -> Result<u32, Kind> {
    let end = position
        .checked_add(length as u64)
        .ok_or(Kind::InvalidArgument)?;
    if end > partition_length as u64 {
        return Err(Kind::InvalidArgument);
    }
    // The partition lies inside a flash of at most 4 GiB, so the sum fits.
    Ok(partition_offset + position as u32)
}

/// The flash range of an erase of `length` bytes at `position` in a
/// partition: a start offset and an end offset. Both ends must be on an
/// erase boundary, because a partial erase would destroy the rest of a block.
pub fn erase_range(
    partition_offset: u32,
    partition_length: usize,
    position: u64,
    length: u64,
) -> Result<(u32, u32), Kind> {
    if !position.is_multiple_of(ERASE_SIZE as u64) || !length.is_multiple_of(ERASE_SIZE as u64) {
        return Err(Kind::InvalidArgument);
    }
    let length = usize::try_from(length).map_err(|_| Kind::InvalidArgument)?;
    let start = access_offset(partition_offset, partition_length, position, length)?;
    Ok((start, start + length as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLASH_SIZE: usize = 4 * 1024 * 1024;

    #[test]
    fn partition_offset_accepts_an_aligned_partition() {
        assert_eq!(
            partition_offset(0x1020_0000, 0x20_0000, FLASH_SIZE),
            Ok(0x20_0000)
        );
        assert_eq!(partition_offset(XIP_BASE, FLASH_SIZE, FLASH_SIZE), Ok(0));
    }

    #[test]
    fn partition_offset_refuses_bad_partitions() {
        // Below the XIP window.
        assert_eq!(
            partition_offset(0x0FFF_F000, 0x1000, FLASH_SIZE),
            Err(Kind::InvalidArgument)
        );
        // Zero length.
        assert_eq!(
            partition_offset(0x1020_0000, 0, FLASH_SIZE),
            Err(Kind::InvalidArgument)
        );
        // Not on an erase boundary.
        assert_eq!(
            partition_offset(0x1020_0100, 0x1000, FLASH_SIZE),
            Err(Kind::InvalidArgument)
        );
        assert_eq!(
            partition_offset(0x1020_0000, 0x1100, FLASH_SIZE),
            Err(Kind::InvalidArgument)
        );
        // Past the end of the flash.
        assert_eq!(
            partition_offset(0x1030_0000, 0x20_0000, FLASH_SIZE),
            Err(Kind::InvalidArgument)
        );
        // Arithmetic overflow.
        assert_eq!(
            partition_offset(usize::MAX - 0xFFF, 0x1000, usize::MAX),
            Err(Kind::InvalidArgument)
        );
    }

    #[test]
    fn access_offset_stays_inside_the_partition() {
        assert_eq!(access_offset(0x20_0000, 0x1000, 0, 0x1000), Ok(0x20_0000));
        assert_eq!(access_offset(0x20_0000, 0x1000, 0xFFF, 1), Ok(0x20_0FFF));
        assert_eq!(access_offset(0x20_0000, 0x1000, 0x1000, 0), Ok(0x20_1000));
        assert_eq!(
            access_offset(0x20_0000, 0x1000, 0xFFF, 2),
            Err(Kind::InvalidArgument)
        );
        assert_eq!(
            access_offset(0x20_0000, 0x1000, u64::MAX, 1),
            Err(Kind::InvalidArgument)
        );
    }

    #[test]
    fn erase_range_needs_whole_blocks() {
        assert_eq!(
            erase_range(0x20_0000, 0x4000, 0x1000, 0x2000),
            Ok((0x20_1000, 0x20_3000))
        );
        assert_eq!(
            erase_range(0x20_0000, 0x4000, 0x800, 0x1000),
            Err(Kind::InvalidArgument)
        );
        assert_eq!(
            erase_range(0x20_0000, 0x4000, 0, 0x800),
            Err(Kind::InvalidArgument)
        );
        assert_eq!(
            erase_range(0x20_0000, 0x4000, 0x3000, 0x2000),
            Err(Kind::InvalidArgument)
        );
    }
}
