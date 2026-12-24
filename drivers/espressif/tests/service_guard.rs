#[path = "../src/power/service_guard.rs"]
mod service_guard;

use core::sync::atomic::Ordering;
use service_guard::{START_LIMIT, START_LIMIT_WITH_CRASH_REPORTS, STARTS, allow_start, clear};

// One test, because the count is global.
#[test]
fn services_stay_off_after_the_limit_of_starts_without_a_stable_run() {
    for limit in [START_LIMIT, START_LIMIT_WITH_CRASH_REPORTS] {
        clear();
        for _ in 0..limit {
            assert!(allow_start(limit));
        }
        assert!(!allow_start(limit));
        assert!(!allow_start(limit));
        clear();
        assert!(allow_start(limit));

        // A value that the guard never writes starts a new count.
        STARTS.store(u32::MAX, Ordering::SeqCst);
        for _ in 0..limit {
            assert!(allow_start(limit));
        }
        assert!(!allow_start(limit));
    }
}
