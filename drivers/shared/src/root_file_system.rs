//! The LittleFS root file system of a board, on its storage partition.
//!
//! A mount error does not show that the storage is blank. A read error, a
//! change of the LittleFS configuration and a smaller volume also fail the
//! mount. A format then erases files that a computer can still recover. Thus
//! this module formats only blank storage (platforms#459).

use core::time::Duration;

use file_system::{
    AttributeFlags, Attributes, DirectBlockDevice, DirectSynchronousOperations,
    FileSystemOperations, Path, Size,
};
use io_error::{Kind, Result};
use little_fs::{FileSystem, Options};
use task::TaskIdentifier;
use virtual_file_system::{Directory, VirtualFileSystem};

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
                "Cannot mount the storage ({error}). The boot stops and does not change the storage. {}",
                advice(error)
            );
            task::Manager::sleep(Duration::from_secs(10)).await;
        },
    }
}

/// What the owner of the board must do after `error` of
/// [`mount_or_format_blank`].
///
/// Only after an error of the stored data can an erase help. The text first
/// names the firmware that wrote the data, because it can still read them. It
/// says "as an update", because a full installation writes the storage too.
/// After each other error, such as a read error, the data can be intact.
pub const fn advice(error: Kind) -> &'static str {
    match error {
        Kind::CorruptData | Kind::InvalidArgument => {
            "A different firmware version wrote it, or it is damaged. To keep its data, write only the firmware that wrote it, as an update. A full installation or an erase deletes all its data"
        }
        _ => {
            "Its data can be intact: do not erase it. Remove the power, then start the board again"
        }
    }
}

/// Mounts the LittleFS file system of `device`. Formats the device first when
/// it is blank. Returns `true` with the file system after a format.
///
/// The device is blank when the mount finds no valid metadata
/// ([`Kind::CorruptData`]) and neither of the two superblock blocks holds the
/// LittleFS magic. Erased storage is blank.
///
/// This function also calls [`check_root`]. Without this check, the first access
/// of the start panics, and the board restarts again and again.
///
/// # Errors
///
/// Returns an error, and does not write the device, when the device is not
/// blank:
///
/// - [`Kind::CorruptData`] for a damaged volume and for another record format;
/// - [`Kind::InvalidArgument`] for a volume with another block count;
/// - the error of the device when a read fails.
///
/// Returns the format error when the firmware cannot format a blank device.
pub fn mount_or_format_blank(
    device: &'static dyn DirectBlockDevice,
    options: Options,
) -> Result<(FileSystem, bool)> {
    match FileSystem::new(device, options) {
        Ok(file_system) => {
            check_root(&file_system)?;
            Ok((file_system, false))
        }
        // A read error here must not look like damaged data.
        Err(Kind::CorruptData) if !holds_magic(device)? => {
            log::warning!(target: "storage", "The storage is blank, formatting it");
            FileSystem::new_format(device, options).map(|file_system| (file_system, true))
        }
        Err(error) => Err(error),
    }
}

/// Reads the record of the root directory of a mounted `file_system`.
///
/// LittleFS also mounts a volume whose entries have another record format
/// (core#1541). Each mount of an existing volume must thus call this function
/// before the start uses the volume.
///
/// # Errors
///
/// Returns [`Kind::CorruptData`] for another record format, or the error of the
/// device when a read fails.
pub fn check_root(file_system: &FileSystem) -> Result<()> {
    let mut attributes = Attributes::new().set_mask(AttributeFlags::Kind);
    file_system.get_attributes(Path::ROOT, &mut attributes)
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

/// Removes the entry of an earlier boot at `path`, before the firmware mounts
/// a built-in application there. Returns whether the path is free.
///
/// The root file system keeps these entries. This function removes:
///
/// - a character device, which an earlier boot mounted;
/// - an empty file without attributes. A power loss while LittleFS creates
///   the entry of an application leaves this (platforms#509). It holds no
///   data.
///
/// It keeps each other entry, which can be data of the user, and logs a
/// warning. The task yields after the file system calls, so that other tasks
/// run in between (platforms#506).
pub async fn free_application_entry(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: &str,
) -> bool {
    let statistics = virtual_file_system
        .get_statistics_for_task(task, &path)
        .await;
    task::yield_now().await;
    let replace = match statistics {
        Ok(statistics) if statistics.kind == file_system::Kind::CharacterDevice => true,
        Ok(statistics) => {
            log::warning!(
                "Xila: {path} is not mounted: it holds a {:?}, which is kept",
                statistics.kind
            );
            return false;
        }
        Err(Kind::NotFound) => return true,
        Err(Kind::MissingAttribute) => is_empty_file(virtual_file_system, task, path).await,
        Err(error) => {
            log::warning!("Xila: {path} is not mounted: {error}");
            return false;
        }
    };
    if !replace {
        log::warning!(
            "Xila: {path} is not mounted: it holds data without attributes, which is kept"
        );
        return false;
    }
    let removed = virtual_file_system.remove(task, path).await;
    task::yield_now().await;
    if let Err(error) = removed {
        log::warning!("Xila: {path} is not mounted: cannot replace the old entry: {error}");
        return false;
    }
    true
}

/// Whether `path` is a file of 0 bytes. An entry without attributes has no
/// statistics, but its directory reports its kind and its size.
async fn is_empty_file(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: &str,
) -> bool {
    let path = Path::from_str(path);
    let (Some(parent), Some(name)) = (path.go_parent(), path.get_file_name()) else {
        return false;
    };
    let Ok(mut directory) = Directory::open(virtual_file_system, task, parent).await else {
        return false;
    };
    while let Ok(Some(entry)) = directory.read().await {
        if entry.name == name {
            return entry.kind == file_system::Kind::File && entry.size == 0;
        }
    }
    false
}
