//! Counters of the transmitter stops and starts (feature `i2s-diagnostics`).
//!
//! The board test reads them before and after each half of a tone, to find
//! out why the transmitter stops. The driver counts one stop each time
//! `TX_IDLE` makes it count an underrun, and sorts the stop by the full
//! descriptors that the DMA still owned:
//!
//! - none: the ring ran empty, so the writer was too slow;
//! - some: the DMA stopped before descriptors that the CPU had already
//!   filled. The DMA had read the descriptor before the CPU gave it to the
//!   DMA.
//!
//! It also reads `TX_IDLE` again 64 microseconds after it first reads it
//! set. A bit that is clear then shows a transmitter that did not stop.

use core::sync::atomic::{AtomicU32, Ordering};

use embassy_time::{Duration, Instant};

use super::logic::{DESCRIPTORS, queue};

/// DMA transfers that started.
pub static STARTS: AtomicU32 = AtomicU32::new(0);
/// Starts that failed: `TX_UPDATE` stayed set, or esp-hal refused the
/// transfer.
pub static START_FAILURES: AtomicU32 = AtomicU32::new(0);
/// Stops where the DMA owned no full descriptor.
pub static EMPTY_STOPS: AtomicU32 = AtomicU32::new(0);
/// Stops where the DMA still owned full descriptors.
pub static QUEUED_STOPS: AtomicU32 = AtomicU32::new(0);
/// The bytes of the full descriptors that the DMA still owned at the
/// `QUEUED_STOPS` stops.
pub static QUEUED_BYTES: AtomicU32 = AtomicU32::new(0);
/// Stops where `TX_IDLE` was clear again 64 microseconds later.
pub static TRANSIENT_IDLE: AtomicU32 = AtomicU32::new(0);

/// A copy of all counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub starts: u32,
    pub start_failures: u32,
    pub empty_stops: u32,
    pub queued_stops: u32,
    pub queued_bytes: u32,
    pub transient_idle: u32,
}

impl Counters {
    /// Reads all counters.
    pub fn read() -> Self {
        Self {
            starts: STARTS.load(Ordering::Relaxed),
            start_failures: START_FAILURES.load(Ordering::Relaxed),
            empty_stops: EMPTY_STOPS.load(Ordering::Relaxed),
            queued_stops: QUEUED_STOPS.load(Ordering::Relaxed),
            queued_bytes: QUEUED_BYTES.load(Ordering::Relaxed),
            transient_idle: TRANSIENT_IDLE.load(Ordering::Relaxed),
        }
    }

    /// The counts since `earlier`.
    pub fn since(self, earlier: Self) -> Self {
        Self {
            starts: self.starts.wrapping_sub(earlier.starts),
            start_failures: self.start_failures.wrapping_sub(earlier.start_failures),
            empty_stops: self.empty_stops.wrapping_sub(earlier.empty_stops),
            queued_stops: self.queued_stops.wrapping_sub(earlier.queued_stops),
            queued_bytes: self.queued_bytes.wrapping_sub(earlier.queued_bytes),
            transient_idle: self.transient_idle.wrapping_sub(earlier.transient_idle),
        }
    }
}

pub(super) fn count(counter: &AtomicU32, value: u32) {
    counter.fetch_add(value, Ordering::Relaxed);
}

/// Reads `TX_IDLE` again after 64 microseconds. It busy-waits with the state
/// lock held, which is acceptable only in a diagnostic build.
pub(super) fn check_idle(is_idle: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_micros(64);
    while Instant::now() < end {}
    if !is_idle() {
        count(&TRANSIENT_IDLE, 1);
    }
}

/// Sorts one stop by the full descriptors that the DMA still owned.
pub(super) fn stop(dma_owned: [bool; DESCRIPTORS], position: usize, descriptor_bytes: usize) {
    let queued = queue(dma_owned, position, descriptor_bytes).descriptors * descriptor_bytes;
    if queued == 0 {
        count(&EMPTY_STOPS, 1);
    } else {
        count(&QUEUED_STOPS, 1);
        count(&QUEUED_BYTES, queued as u32);
    }
}
