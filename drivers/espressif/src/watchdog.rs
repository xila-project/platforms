//! Operating system watchdog on timer group 1. Timer group 0 stays with the
//! time driver or the Wi-Fi scheduler and its startup watchdog. On the ESP32,
//! the system time can share timer group 1 with this watchdog: the group
//! timer feeds the time driver and the group watchdog feeds the supervisor.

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
    /// Takes timer group 1, after `esp_hal::init` has disabled its watchdog.
    pub fn new(timer_group: TIMG1<'static>) -> Self {
        Self::from_wdt(TimerGroup::new(timer_group).wdt)
    }

    /// Takes the watchdog of timer group 1, when the group's timer feeds the
    /// time driver. On the ESP32, a build with Wi-Fi gives timer group 0 to
    /// the Wi-Fi driver, and the system time shares timer group 1 with this
    /// watchdog.
    pub fn from_wdt(watchdog: Wdt<TIMG1<'static>>) -> Self {
        let watchdog = Self {
            watchdog,
            running: false,
        };
        #[cfg(feature = "esp32p4")]
        watchdog.apply_configuration();
        watchdog
    }

    #[cfg(feature = "esp32p4")]
    fn apply_configuration(&self) {
        // esp-hal 1.2.3 applies the update strobe on the ESP32-C2, C3 and C6
        // only, and omits it on the ESP32-P4. Platforms #364 tracks removal.
        let registers = TIMG1::regs();
        // SAFETY: this controller owns timer group 1 and uses its write key.
        registers
            .wdtwprotect()
            .write(|writer| unsafe { writer.wdt_wkey().bits(0x50D8_3AA1) });
        registers
            .wdtconfig0()
            .modify(|_, writer| writer.wdt_conf_update_en().set_bit());
        // SAFETY: a zero write key restores write protection.
        registers
            .wdtwprotect()
            .write(|writer| unsafe { writer.wdt_wkey().bits(0) });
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
        #[cfg(feature = "esp32p4")]
        self.apply_configuration();
        // Enabling selects a system reset at stage 0 and turns off later stages.
        self.watchdog.enable();
        #[cfg(feature = "esp32p4")]
        self.apply_configuration();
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
            #[cfg(feature = "esp32p4")]
            self.apply_configuration();
            self.running = false;
        }
        Ok(())
    }

    fn can_stop(&self) -> bool {
        true
    }
}
