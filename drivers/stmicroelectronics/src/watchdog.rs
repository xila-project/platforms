//! Independent watchdog (IWDG). A software reset leaves it running.
//!
//! The internal low speed oscillator clocks the watchdog. Its frequency is
//! between 17 kHz and 47 kHz, so the real period is between 0.68 and 1.9 times
//! the requested period.

use core::time::Duration;

use embassy_stm32::{Peri, pac, peripherals::IWDG, wdg::IndependentWatchdog};
use peripherals::watchdog::{Error, WatchdogController};

/// Longest period: the 12-bit counter at the 32 kHz clock divided by 256.
const MAXIMUM_TIMEOUT: Duration = Duration::from_millis(32_760);
const MINIMUM_TIMEOUT: Duration = Duration::from_millis(1);

pub struct StWatchdog {
    peripheral: Option<Peri<'static, IWDG>>,
    watchdog: Option<IndependentWatchdog<'static, IWDG>>,
}

impl StWatchdog {
    pub fn new(peripheral: Peri<'static, IWDG>) -> Self {
        Self {
            peripheral: Some(peripheral),
            watchdog: None,
        }
    }
}

impl WatchdogController for StWatchdog {
    fn start(&mut self, timeout: Duration) -> Result<(), Error> {
        if !(MINIMUM_TIMEOUT..=MAXIMUM_TIMEOUT).contains(&timeout) {
            return Err(Error::InvalidTimeout);
        }
        let peripheral = self.peripheral.take().ok_or(Error::Unsupported)?;
        // Stop the counter while a debugger halts the core.
        pac::DBGMCU
            .apb1fzr()
            .modify(|register| register.set_iwdg(true));
        let mut watchdog = IndependentWatchdog::new(peripheral, timeout.as_micros() as u32);
        watchdog.unleash();
        self.watchdog = Some(watchdog);
        Ok(())
    }

    fn feed(&mut self) {
        if let Some(watchdog) = &mut self.watchdog {
            watchdog.pet();
        }
    }
}
