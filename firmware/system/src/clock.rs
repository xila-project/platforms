//! The clocks that a product can start with.

use alloc::boxed::Box;
use core::time::Duration;

use xila::{
    file_system::CharacterDevice,
    time::{ClockSource, Manager, RealtimeSample, RealtimeSource, Timestamp},
};

/// The device `/devices/time/clock`, and how the time manager gets the date. The file
/// system needs a date, so the start reads it first.
pub struct Clock {
    pub(crate) device: &'static dyn CharacterDevice,
    pub(crate) start: Box<dyn FnOnce() -> Manager<'static>>,
}

impl Clock {
    /// The clock of the host.
    pub fn host<S: RealtimeSource + CharacterDevice>(source: &'static S) -> Self {
        Self {
            device: source,
            start: Box::new(|| Manager::new(source).expect("Failed to read the clock of the host")),
        }
    }

    /// The date of the build, in seconds since the Unix epoch, for a clock that does not
    /// survive a power cycle. `correct` can then set a better date. The build date is its
    /// own source, so no task writes it to a real-time clock.
    pub fn build_date(
        device: &'static dyn CharacterDevice,
        seconds: i64,
        correct: impl FnOnce(&Manager<'static>) + 'static,
    ) -> Self {
        let start = move || {
            let manager = Manager::unsynchronized();
            manager
                .set_realtime(RealtimeSample {
                    timestamp: Timestamp::from_seconds(seconds),
                    source: ClockSource::BuildDate,
                    resolution: Duration::from_secs(1),
                    accuracy: None,
                })
                .expect("Invalid build date");
            correct(&manager);
            manager
        };
        Self {
            device,
            start: Box::new(start),
        }
    }
}
