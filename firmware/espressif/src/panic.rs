//! Restart the board after a panic.

#[cfg(target_arch = "xtensa")]
use core::fmt;

#[cfg(target_arch = "xtensa")]
use drivers_espressif::backtrace::{self, Registers};
use esp_hal::{delay::Delay, system::software_reset};

/// The time between the panic message and the restart.
///
/// A person can read the message and see the stopped screen. If each start
/// panics, `espflash` has this time to connect between two restarts. The delay
/// is shorter than each watchdog timeout of the boards (decision 0087).
const RESTART_DELAY_MILLISECONDS: u32 = 5_000;

/// The calls that led to a panic, as one line of addresses after the message.
///
/// The release images of the Xtensa boards hold no source locations. The ELF
/// file of the release gives the line of each address (decision 0115). The
/// RISC-V images keep the locations and have no stack walk.
pub struct Backtrace(#[cfg(target_arch = "xtensa")] Registers);

#[cfg(target_arch = "xtensa")]
impl Backtrace {
    /// The largest number of addresses in the line.
    const MAXIMUM_CALLS: usize = 16;

    /// The calls that led to `registers`.
    ///
    /// # Safety
    /// The function that captured `registers` must never return.
    pub(crate) unsafe fn new(registers: Registers) -> Self {
        Self(registers)
    }
}

#[cfg(target_arch = "xtensa")]
impl fmt::Display for Backtrace {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Registers {
            stack_pointer,
            link_register,
        } = self.0;
        write!(
            formatter,
            "\r\nBacktrace: {:#x}",
            link_register.saturating_sub(3)
        )?;
        // The panic can come from any stack: a Wi-Fi thread, the second core or
        // a native program. The bounds are thus the memory of all the stacks.
        // SAFETY: The internal data RAM is readable, and the frame of the
        // captured registers is active until the restart.
        let calls = unsafe { backtrace::calls(stack_pointer, backtrace::INTERNAL_DATA_RAM) };
        for address in calls.take(Self::MAXIMUM_CALLS - 1) {
            write!(formatter, " {address:#x}")?;
        }
        Ok(())
    }
}

/// Send the panic message with `report`, wait, then restart the chip.
///
/// The critical section masks the interrupts, so the Wi-Fi scheduler cannot
/// continue another thread. If the second core runs, it stops at its next
/// critical section. The delay polls a hardware counter and needs no interrupt.
#[cold]
pub fn restart(report: impl FnOnce(Backtrace)) -> ! {
    #[cfg(target_arch = "xtensa")]
    // SAFETY: This function never returns.
    let backtrace = unsafe { Backtrace::new(Registers::capture()) };
    #[cfg(not(target_arch = "xtensa"))]
    let backtrace = Backtrace();
    critical_section::with(|_| {
        report(backtrace);
        Delay::new().delay_millis(RESTART_DELAY_MILLISECONDS);
        software_reset()
    })
}
