//! Shared helpers for native runtime integration tests.
#![allow(dead_code)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Child,
    sync::atomic::{AtomicU64, Ordering},
};
use xila::{
    file_system::{
        AccessFlags, AttributeFlags, Attributes, BaseOperations, Context,
        DirectSynchronousOperations, FileSystemOperations, Kind, Permissions,
        SynchronousOperations,
        mbr::{Mbr, PartitionKind, XILA_DISK_SIGNATURE},
    },
    little_fs,
};

#[cfg(target_os = "linux")]
pub mod console;
#[cfg(target_os = "linux")]
pub mod graphical;

pub const DISK_SIZE: u64 = 4 * 1024 * 1024;
static NEXT: AtomicU64 = AtomicU64::new(0);

pub struct TempDirectory(pub PathBuf);

impl TempDirectory {
    pub fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "{prefix}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub struct Runtime(pub Child);

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Formats a new MBR and LittleFS seed image at `path` and runs `populate` on it.
pub fn create_seed_image(path: &Path, populate: impl FnOnce(&little_fs::FileSystem)) {
    fs::File::create_new(path)
        .unwrap()
        .set_len(DISK_SIZE)
        .unwrap();
    let drive = Box::leak(Box::new(
        drivers_std::drive_file::FileDrive::open(path).unwrap(),
    ));
    let partition = Mbr::format_disk_with_signature_and_partition(
        drive,
        XILA_DISK_SIGNATURE,
        PartitionKind::Xila,
    )
    .unwrap();
    let file_system = little_fs::FileSystem::new_format(
        Box::leak(Box::new(partition)),
        little_fs::Options::new(256),
    )
    .unwrap();
    populate(&file_system);
    drop(file_system);
    DirectSynchronousOperations::flush_sync(drive).unwrap();
    drive.close();
}

pub fn create_directory(file_system: &little_fs::FileSystem, path: &str, mode: u16) {
    let attributes = Attributes::new()
        .set_mask(AttributeFlags::all().difference(AttributeFlags::Size | AttributeFlags::Links))
        .set_kind(Kind::Directory)
        .set_permissions(Permissions::from_octal(mode).unwrap());
    file_system
        .create_directory(path.as_ref(), &Attributes::new())
        .unwrap();
    file_system
        .set_attributes(path.as_ref(), &attributes)
        .unwrap();
}

pub fn create_file(file_system: &little_fs::FileSystem, path: &str, contents: &[u8], mode: u16) {
    let attributes = Attributes::new()
        .set_mask(AttributeFlags::all().difference(AttributeFlags::Size | AttributeFlags::Links))
        .set_kind(Kind::File)
        .set_permissions(Permissions::from_octal(mode).unwrap());
    file_system
        .create_file(path.as_ref(), &Attributes::new())
        .unwrap();
    let mut context = Context::new_empty();
    file_system
        .lookup_file(&mut context, path.as_ref(), AccessFlags::Write.into())
        .unwrap();
    file_system.write_sync(&mut context, contents, 0).unwrap();
    file_system.close(&mut context).unwrap();
    file_system
        .set_attributes(path.as_ref(), &attributes)
        .unwrap();
}
