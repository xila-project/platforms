//! Operating system watchdog on timer group 1. Timer group 0 remains
//! available for the time driver or the Wi-Fi startup watchdog.

use core::time::Duration;

use esp_hal::{
    peripherals::TIMG1,
    timer::timg::{MwdtStage, TimerGroup, Wdt},
};
use peripherals::watchdog::{Error, WatchdogController};

pub struct TimerGroupWatchdog {
    watchdog: Wdt<TIMG1<'static>>,
    running: bool,
}

impl TimerGroupWatchdog {
    /// Takes timer group 1 after `esp_hal::init` has disabled the watchdog.
    pub fn new(timer_group: TIMG1<'static>) -> Self {
        Self {
            watchdog: TimerGroup::new(timer_group).wdt,
            running: false,
        }
    }
}

impl WatchdogController for TimerGroupWatchdog {
    fn start(&mut self, timeout: Duration) -> Result<(), Error> {
        // Bound the tick conversion in esp-hal and stay within the stage
        // counter range with the available prescaler on every board.
        let microseconds = u32::try_from(timeout.as_micros()).map_err(|_| Error::InvalidTimeout)?;
        if microseconds == 0 {
            return Err(Error::InvalidTimeout);
        }
        self.stop()?;
        self.watchdog.set_timeout(
            MwdtStage::Stage0,
            esp_hal::time::Duration::from_micros(u64::from(microseconds)),
        );
        // Enabling selects a system reset at stage 0 and turns off later stages.
        self.watchdog.enable();
        self.watchdog.feed();
        self.running = true;
        Ok(())
    }

    fn feed(&mut self) {
        self.watchdog.feed();
    }

    fn stop(&mut self) -> Result<(), Error> {
        if self.running {
            self.watchdog.disable();
            self.running = false;
        }
        Ok(())
    }

    fn can_stop(&self) -> bool {
        true
    }
}
