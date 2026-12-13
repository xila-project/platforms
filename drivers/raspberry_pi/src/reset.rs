//! Resets of the RP2350, and the scratch registers that survive them.
//!
//! A reset goes through the watchdog, not through `SCB::sys_reset`: on the
//! RP2350, `sys_reset` resets core 0 only and leaves the other peripherals
//! running. The watchdog reset clears every peripheral except the
//! oscillators, and keeps the watchdog scratch registers.

use embassy_rp::peripherals::WATCHDOG;
use embassy_rp::watchdog::Watchdog;

/// The number of watchdog scratch registers free for the firmware: the boot
/// ROM uses registers 4 to 7 for its reboot parameters.
pub const SCRATCH_COUNT: usize = 4;

fn watchdog() -> Watchdog {
    // SAFETY: the functions of this module only read and write the scratch
    // registers and trigger a reset. They never change the timeout of a
    // running watchdog.
    Watchdog::new(unsafe { WATCHDOG::steal() })
}

/// Reads the watchdog scratch register `index`, below [`SCRATCH_COUNT`].
pub fn scratch(index: usize) -> u32 {
    assert!(index < SCRATCH_COUNT);
    watchdog().get_scratch(index)
}

/// Writes the watchdog scratch register `index`, below [`SCRATCH_COUNT`].
pub fn set_scratch(index: usize, value: u32) {
    assert!(index < SCRATCH_COUNT);
    watchdog().set_scratch(index, value)
}

/// Whether the watchdog timed out before the last reset. A reset that
/// [`restart`] requested does not count.
pub fn watchdog_timed_out() -> bool {
    matches!(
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
