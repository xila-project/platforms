//! Keep the console available after an unexpected restart (decision 0095).

#[cfg(not(target_os = "none"))]
use core::sync::atomic::AtomicU32;
use core::sync::atomic::Ordering;
#[cfg(target_os = "none")]
use portable_atomic::AtomicU32;

/// Starts that no stable run follows, after which the services are skipped.
pub const START_LIMIT: u32 = 3;

/// The limit with crash reports. It is below the crash loop limit of Core: the
/// third panic in a row stops the board.
pub const START_LIMIT_WITH_CRASH_REPORTS: u32 = 2;

// Startup clears this word on power-up. A software reset preserves it.
#[cfg_attr(target_os = "none", esp_hal::ram(unstable(rtc_fast, persistent)))]
pub(super) static STARTS: AtomicU32 = AtomicU32::new(0);

/// Count one start, unless `limit` starts had no stable run. Call from the boot
/// task, before the supervisor can run.
pub fn allow_start(limit: u32) -> bool {
    let starts = match STARTS.load(Ordering::Relaxed) {
        // The guard never writes such a value, so it is not a count.
        starts if starts > START_LIMIT => 0,
        starts if starts >= limit => return false,
        starts => starts,
    };
    STARTS.store(starts + 1, Ordering::SeqCst);
    true
}

/// Call after a stable run and on an orderly restart.
pub fn clear() {
    STARTS.store(0, Ordering::SeqCst);
}
