//! Restart the board after a panic.

use esp_hal::{delay::Delay, system::software_reset};

/// The time between the panic message and the restart.
///
/// A person can read the message and see the stopped screen. If each start
/// panics, `espflash` has this time to connect between two restarts. The delay
/// is shorter than each watchdog timeout of the boards (decision 0087).
const RESTART_DELAY_MILLISECONDS: u32 = 5_000;

/// Send the panic message with `report`, wait, then restart the chip.
///
/// The critical section masks the interrupts, so the Wi-Fi scheduler cannot
/// continue another thread. If the second core runs, it stops at its next
/// critical section. The delay polls a hardware counter and needs no interrupt.
#[cold]
pub fn restart(report: impl FnOnce()) -> ! {
    critical_section::with(|_| {
        report();
        Delay::new().delay_millis(RESTART_DELAY_MILLISECONDS);
        software_reset()
    })
}
