//! RP2350 watchdog for the Xila watchdog supervisor.

use core::time::Duration;

use embassy_rp::Peri;
use embassy_rp::peripherals::WATCHDOG;
use embassy_rp::watchdog::Watchdog;
use peripherals::watchdog::{Error, WatchdogController};

/// The longest timeout: the counter has 24 bits and counts microseconds.
pub const MAXIMUM_TIMEOUT: Duration = Duration::from_micros(0xFF_FFFF);

pub struct RaspberryPiWatchdog {
    watchdog: Watchdog,
    timeout: Option<embassy_time::Duration>,
}

impl RaspberryPiWatchdog {
    pub fn new(peripheral: Peri<'static, WATCHDOG>) -> Self {
        Self {
            watchdog: Watchdog::new(peripheral),
            timeout: None,
        }
    }
}

impl WatchdogController for RaspberryPiWatchdog {
    fn start(&mut self, timeout: Duration) -> Result<(), Error> {
        if timeout.is_zero() || timeout > MAXIMUM_TIMEOUT {
            return Err(Error::InvalidTimeout);
        }
        // A debugger that halts the cores also halts the countdown.
        self.watchdog.pause_on_debug(true);
        let timeout = embassy_time::Duration::from_micros(timeout.as_micros() as u64);
        crate::reset::set_watchdog_marker(true);
        self.watchdog.start(timeout);
        self.timeout = Some(timeout);
        Ok(())
    }

    fn feed(&mut self) {
        if let Some(timeout) = self.timeout {
            self.watchdog.feed(timeout);
        }
    }

    fn stop(&mut self) -> Result<(), Error> {
        self.watchdog.stop();
        crate::reset::set_watchdog_marker(false);
        self.timeout = None;
        Ok(())
    }

    fn can_stop(&self) -> bool {
        true
    }
}
