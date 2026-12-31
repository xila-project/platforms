//! What the two host products share: the parts that each Xila product must have.

use std::path::Path;

use drivers_std::{
    console::{StandardErrorDevice, StandardInDevice, StandardOutDevice},
    devices::TimeDevice,
    drive_file::FileDrive,
};
use system::{Base, Clock, Console, Storage};
use xila::{file_system::CharacterDevice, io_error, little_fs};

/// The parts of the host, with the root file system that `mount` gives.
pub fn base(mount: impl FnOnce() -> little_fs::FileSystem + 'static) -> Base {
    use std::hash::{BuildHasher, Hasher};

    Base::new(
        Storage::Mounted(Box::new(mount)),
        Clock::host(&TimeDevice),
        Console::new(&StandardInDevice, &StandardOutDevice).error(&StandardErrorDevice),
        &drivers_shared::devices::RandomDevice,
        // The standard library gives a new random state to each process.
        std::hash::RandomState::new().build_hasher().finish() as u32,
    )
}

pub fn open_disk(path: &Path) -> std::io::Result<&'static FileDrive> {
    Ok(Box::leak(Box::new(FileDrive::open(path)?)))
}

/// Mounts the existing disk at `path`. The error is the message for the user.
pub fn mount_disk(path: &Path, drive: &'static FileDrive) -> Result<little_fs::FileSystem, String> {
    little_fs::mount_disk(drive, little_fs::Options::new(256))
        .and_then(|file_system| {
            drivers_shared::root_file_system::check_root(&file_system)?;
            Ok(file_system)
        })
        .map_err(|error| {
            let advice = match error {
                io_error::Kind::CorruptData | io_error::Kind::InvalidArgument => {
                    "It is damaged, or a different version of Xila wrote it. To start a new installation, use another disk path. The files of this disk are not in the new installation"
                }
                _ => "Its data can be intact: do not delete it",
            };
            format!(
                "Cannot mount the disk {} ({error}). The disk is not changed. {advice}.",
                path.display()
            )
        })
}

/// The program that runs WebAssembly files.
pub fn wasm_runtime() -> &'static dyn CharacterDevice {
    #[cfg(feature = "wasm-engine-wamr")]
    let engine = wasm::WamrEngine::DEFAULT;
    #[cfg(not(feature = "wasm-engine-wamr"))]
    let engine = wasm::WasmiEngine::DEFAULT;
    Box::leak(Box::new(wasm::WasmExecutable::new(engine)))
}

/// Keeps the recent log lines. The host has the memory for a large ring.
#[cfg(feature = "log-ring")]
pub fn install_log_ring() {
    static LOG_RING: drivers_shared::log_ring::RingBuffer<{ 64 * 1024 }> =
        drivers_shared::log_ring::RingBuffer::new();
    drivers_shared::log_ring::install(&LOG_RING);
}
