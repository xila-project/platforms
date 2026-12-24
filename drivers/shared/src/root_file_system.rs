//! The LittleFS root file system of a board, on its storage partition.
//!
//! A mount error does not show that the storage is blank. A read error, a
//! change of the LittleFS configuration and a smaller volume also fail the
//! mount. A format then erases files that a computer can still recover. Thus
//! this module formats only blank storage (platforms#459).

use core::time::Duration;

use file_system::{DirectBlockDevice, Size};
use io_error::{Kind, Result};
use little_fs::{FileSystem, Options};

/// Mounts the root file system of `device` for a boot, and formats blank
/// storage first. Returns `true` with the file system after a format.
///
/// When [`mount_or_format_blank`] fails, this function does not return. It
/// repeats a console message, so that a terminal that connects late also shows
/// it. The other tasks continue to run.
pub async fn mount(device: &'static dyn DirectBlockDevice, options: Options) -> (FileSystem, bool) {
    match mount_or_format_blank(device, options) {
        Ok(mounted) => mounted,
        Err(error) => loop {
            log::error!(
                target: "storage",
                "Cannot mount the storage ({error}). The boot stops. Only blank storage is formatted; erase it to format it"
            );
            task::Manager::sleep(Duration::from_secs(10)).await;
        },
    }
}

/// Mounts the LittleFS file system of `device`. Formats the device first when
/// it is blank. Returns `true` with the file system after a format.
///
/// The device is blank when the mount finds no valid metadata
/// ([`Kind::CorruptData`]) and neither of the two superblock blocks holds the
/// LittleFS magic. Erased storage is blank.
///
/// # Errors
///
/// Returns the mount error, and does not write the device, when the device is
/// not blank or the magic cannot be read. Returns the format error when the
/// firmware cannot format a blank device.
pub fn mount_or_format_blank(
    device: &'static dyn DirectBlockDevice,
    options: Options,
) -> Result<(FileSystem, bool)> {
    match FileSystem::new(device, options) {
        Ok(file_system) => Ok((file_system, false)),
        Err(Kind::CorruptData) if matches!(holds_magic(device), Ok(false)) => {
            log::warning!(target: "storage", "The storage is blank, formatting it");
            FileSystem::new_format(device, options).map(|file_system| (file_system, true))
        }
        Err(error) => Err(error),
    }
}

/// Whether block 0 or block 1, the LittleFS superblock pair, holds the magic.
///
/// # Errors
///
/// Returns the error of a read of these blocks.
pub fn holds_magic(device: &dyn DirectBlockDevice) -> Result<bool> {
    let block_size = Size::from(device.get_block_size()?);
    // The LittleFS read size: every flash device accepts this access.
    let mut start = [0; 16];
    for block in 0..2 {
        if device.read_sync(&mut start, block * block_size)? != start.len() {
            return Err(Kind::InputOutput);
        }
        // The magic follows the revision count and one tag, 4 bytes each.
        if start[8..] == *b"littlefs" {
            return Ok(true);
        }
    }
    Ok(false)
}
