//! Resets of the RP2350, and the scratch registers that survive them.
//!
//! A reset goes through the watchdog, not through `SCB::sys_reset`: on the
//! RP2350, `sys_reset` resets core 0 only and leaves the other peripherals
//! running. The watchdog reset clears every peripheral except the
//! oscillators, and keeps the watchdog scratch registers.

use embassy_rp::peripherals::WATCHDOG;
use embassy_rp::watchdog::Watchdog;

/// The number of watchdog scratch registers below the boot vector of the boot
/// ROM (registers 4 to 7, RP2350 datasheet 5.4.8.24).
pub const SCRATCH_COUNT: usize = 4;

/// The scratch register that tells that the watchdog of the firmware runs.
/// [`scratch`] and [`set_scratch`] refuse it. The boot ROM keeps its reboot
/// parameters in registers 2 and 3 (RP2350 datasheet 5.2.4.1), so a reboot
/// through the ROM, for example [`enter_bootloader`], overwrites them. Only
/// register 0 is free for the board.
const WATCHDOG_MARKER_REGISTER: usize = 1;

/// The value of [`WATCHDOG_MARKER_REGISTER`] while the watchdog runs.
const WATCHDOG_MARKER: u32 = 0x5844_4F47;

fn watchdog() -> Watchdog {
    // SAFETY: the functions of this module only read and write the scratch
    // registers and trigger a reset. They never change the timeout of a
    // running watchdog.
    Watchdog::new(unsafe { WATCHDOG::steal() })
}

/// Reads the watchdog scratch register `index`: 0, 2 or 3. A reboot through
/// the boot ROM overwrites 2 and 3.
pub fn scratch(index: usize) -> u32 {
    assert!(index < SCRATCH_COUNT && index != WATCHDOG_MARKER_REGISTER);
    watchdog().get_scratch(index)
}

/// Writes the watchdog scratch register `index`: 0, 2 or 3. A reboot through
/// the boot ROM overwrites 2 and 3.
pub fn set_scratch(index: usize, value: u32) {
    assert!(index < SCRATCH_COUNT && index != WATCHDOG_MARKER_REGISTER);
    watchdog().set_scratch(index, value)
}

/// Records whether the watchdog of the firmware runs.
pub(crate) fn set_watchdog_marker(running: bool) {
    let value = if running { WATCHDOG_MARKER } else { 0 };
    watchdog().set_scratch(WATCHDOG_MARKER_REGISTER, value)
}

/// Whether the watchdog of the firmware timed out before the last reset, then
/// forgets it. A reset that [`restart`] requested does not count. The boot ROM
/// also uses the watchdog to reboot (after a UF2 copy or `picotool load -x`):
/// the marker of a running watchdog tells such a reboot from a timeout.
pub fn take_watchdog_timeout() -> bool {
    let running = watchdog().get_scratch(WATCHDOG_MARKER_REGISTER) == WATCHDOG_MARKER;
    set_watchdog_marker(false);
    running
        && matches!(
            watchdog().reset_reason(),
            Some(embassy_rp::watchdog::ResetReason::TimedOut)
        )
}

/// Resets the chip into the firmware.
pub fn restart() -> ! {
    cortex_m::interrupt::disable();
    watchdog().trigger_reset();
    loop {
        cortex_m::asm::wfi();
    }
}

/// Resets the chip into the USB boot mode of its ROM (BOOTSEL): the board
/// appears as a USB drive that takes UF2 files, and as a PICOBOOT device for
/// `picotool`.
pub fn enter_bootloader() -> ! {
    cortex_m::interrupt::disable();
    // The boot ROM resets through the watchdog: this reset is no timeout.
    set_watchdog_marker(false);
    embassy_rp::rom_data::reset_to_usb_boot(0, 0);
    // The ROM reboots after a 10 ms delay.
    loop {
        cortex_m::asm::wfi();
    }
}

/// System power device: a reset, run by the lifecycle after it committed
/// storage. The board cannot cut its own power or sleep yet.
pub struct Power;

impl peripherals::power::PowerController for Power {
    fn capabilities(&self) -> u8 {
        // `device::power::Capabilities::RESTART`.
        2
    }

    fn restart(&mut self, _status: u8) -> Result<(), peripherals::power::Error> {
        restart()
    }
}
