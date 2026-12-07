//! nRF52840 watchdog. A software reset leaves it running.

use core::time::Duration;

use embassy_nrf::{Peri, peripherals::WDT, wdt};
use peripherals::watchdog::{Error, WatchdogController};

pub struct NordicWatchdog {
    peripheral: Option<Peri<'static, WDT>>,
    handle: Option<wdt::WatchdogHandle>,
}

impl NordicWatchdog {
    pub fn new(peripheral: Peri<'static, WDT>) -> Self {
        Self {
            peripheral: Some(peripheral),
            handle: None,
        }
    }
}

impl WatchdogController for NordicWatchdog {
    fn start(&mut self, timeout: Duration) -> Result<(), Error> {
        // Round up so the hardware cannot expire before the requested timeout.
        let ticks = (timeout.as_nanos() * 32_768).div_ceil(1_000_000_000);
        let timeout_ticks = u32::try_from(ticks).map_err(|_| Error::InvalidTimeout)?;
        if timeout_ticks < 15 {
            return Err(Error::InvalidTimeout);
        }
        let peripheral = self.peripheral.take().ok_or(Error::Unsupported)?;
        let mut configuration = wdt::Config::default();
        configuration.timeout_ticks = timeout_ticks;
        configuration.action_during_debug_halt = wdt::HaltConfig::Pause;
        match wdt::Watchdog::try_new(peripheral, configuration) {
            Ok((mut watchdog, [handle])) => {
                // The hardware resets directly. No timeout interrupt is needed.
                watchdog.disable_interrupt();
                self.handle = Some(handle);
                Ok(())
            }
            Err(peripheral) => {
                self.peripheral = Some(peripheral);
                Err(Error::Unsupported)
            }
        }
    }

    fn feed(&mut self) {
        if let Some(handle) = &mut self.handle {
            handle.pet();
        }
    }
}
