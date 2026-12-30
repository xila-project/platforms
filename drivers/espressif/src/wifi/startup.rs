//! The record of the last radio start, and the choice at boot after an
//! interrupted one (decisions 0101 and 0122).
//!
//! It has no hardware access, so that `tests/wifi_startup.rs` covers it.

use alloc::vec::Vec;

use io_error::{Kind, Result};
use task::TaskIdentifier;
use virtual_file_system::{File, VirtualFileSystem};

/// The file that holds a [`State`] as one byte.
///
/// Each radio start changes this file, and no code removes it. A new file or
/// directory at each boot also writes its inode group to the root directory.
/// Each path lookup reads the root directory, so each boot was slower than the
/// one before (platforms#938). For the same reason, the file is not in
/// `/configuration/system`, where the boot reads many files.
const PATH: &str = "/data/system/wifi_start";

/// The progress of the last radio start.
#[derive(Clone, Copy)]
#[repr(u8)]
pub(crate) enum State {
    /// The start returned, also with an error.
    Returned = 0,
    /// The start did not return.
    Started = 1,
    /// The automatic retry did not return.
    Retried = 2,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Boot {
    /// No startup was interrupted.
    Start,
    /// An interrupted startup gets its automatic retry.
    Retry,
    /// The radio stays off at this boot.
    StayOff,
    /// The record cannot be read.
    Unreadable(Kind),
}

/// Stores `state`. A power cut leaves the old state or the new one.
pub(crate) async fn record(
    file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    state: State,
) -> Result<()> {
    File::write_to_path(file_system, task, PATH, &[state as u8]).await
}

pub(crate) async fn at_boot(file_system: &VirtualFileSystem, task: TaskIdentifier) -> Boot {
    let mut contents = Vec::new();
    match File::read_from_path(file_system, task, PATH, &mut contents).await {
        Ok(()) | Err(Kind::NotFound) => (),
        Err(error) => return Boot::Unreadable(error),
    }
    match contents.first() {
        // A power cut during the first record leaves an empty file. The radio
        // starts after the record, so no startup was interrupted.
        None => Boot::Start,
        Some(&state) if state == State::Returned as u8 => Boot::Start,
        Some(&state) if state == State::Retried as u8 => {
            // The next boot tries again. This boot does not reset. After an
            // error here, the next boot also leaves the radio off.
            if let Err(error) = record(file_system, task, State::Started).await {
                log::warning!("Wi-Fi: cannot record the interrupted retry ({error})");
            }
            Boot::StayOff
        }
        Some(_) => Boot::Retry,
    }
}
