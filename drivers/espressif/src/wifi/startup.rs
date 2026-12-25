//! The choice at boot after an interrupted radio startup (decision 0101).
//!
//! It has no hardware access, so that `tests/wifi_startup.rs` covers it.

use io_error::{Kind, Result};

/// The two markers of a radio startup.
pub(crate) trait Markers {
    /// Read the startup marker.
    async fn read_startup(&self) -> Result<()>;
    async fn remove_retry(&self) -> Result<()>;
    async fn create_retry(&self) -> Result<()>;
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Boot {
    /// No startup was interrupted.
    Start,
    /// An interrupted startup gets its automatic retry.
    Retry,
    /// The radio stays off at this boot.
    StayOff,
    /// The startup marker cannot be read.
    Unreadable(Kind),
}

pub(crate) async fn at_boot(markers: &impl Markers) -> Boot {
    match markers.read_startup().await {
        Err(Kind::NotFound) => Boot::Start,
        // A power cut during its creation leaves a marker without attributes.
        Ok(()) | Err(Kind::MissingAttribute) => match markers.remove_retry().await {
            // The retry was also interrupted. With its marker removed, the
            // next boot tries again. This boot does not reset.
            Ok(()) => Boot::StayOff,
            Err(Kind::NotFound) if markers.create_retry().await.is_ok() => Boot::Retry,
            Err(_) => Boot::StayOff,
        },
        Err(error) => Boot::Unreadable(error),
    }
}
