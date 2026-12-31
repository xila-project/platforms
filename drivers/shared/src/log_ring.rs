//! The log ring of Core for the platforms: recent log lines in a static buffer
//! of RAM, `/devices/log`, and the time since boot on each line.
//!
//! Each platform owns the storage and chooses its size, a power of two:
//!
//! ```
//! static LOG_RING: drivers_shared::log_ring::RingBuffer<2048> =
//!     drivers_shared::log_ring::RingBuffer::new();
//! drivers_shared::log_ring::install(&LOG_RING);
//! ```
//!
//! Call [`install`] before the first message, then [`mount`] once `/devices`
//! exists.

use core::time::Duration;

pub use device::log::LOG_PATH;
pub use drivers_core::log::{LogDevice, mount};
pub use log::ring::RingBuffer;

/// Keeps the log lines in `ring`. A second call has no effect.
pub fn install<const CAPACITY: usize>(ring: &'static RingBuffer<CAPACITY>) {
    log::ring::install(ring, time_since_boot);
}

/// The ring calls this clock for each line, also from interrupt handlers, so it
/// must be safe to call there. The time drivers of today are:
///
/// - The nRF, STM32 and Raspberry Pi drivers only read a counter.
/// - The Espressif driver reads its counter in a critical section, so a handler
///   cannot interrupt that read.
/// - The host and the browser have no interrupt handlers.
fn time_since_boot() -> Duration {
    Duration::from_micros(embassy_time::Instant::now().as_micros())
}
