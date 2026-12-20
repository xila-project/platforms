mod signal;

#[cfg(all(feature = "power-management", feature = "esp32s3"))]
use crate::light_sleep::{self, EspressifSleep};

#[cfg(all(feature = "power-management", feature = "esp32s3"))]
pub use crate::light_sleep::initialize as initialize_light_sleep;

use embassy_executor::{Spawner, raw};
use signal::WorkSignal;
use static_cell::StaticCell;
use task::metrics::ExecutorActivity;
use task::watchdog::ExecutorHeartbeat;

static WORK: WorkSignal = WorkSignal::new();

#[cfg(all(feature = "power-management", feature = "esp32s3"))]
pub(crate) fn work_is_pending() -> bool {
    WORK.is_pending()
}
static EXECUTOR: StaticCell<Executor> = StaticCell::new();

#[unsafe(export_name = "__pender")]
fn pend_executor(_context: *mut ()) {
    WORK.signal();
}

/// Single-core Embassy executor for Espressif targets.
pub struct Executor {
    inner: raw::Executor,
    #[cfg(all(feature = "power-management", feature = "esp32s3"))]
    light_sleep: Option<EspressifSleep>,
}

impl Executor {
    /// Takes the executor from static storage. Panics if it has already been taken.
    pub fn take() -> &'static mut Self {
        EXECUTOR.init(Self {
            inner: raw::Executor::new(core::ptr::null_mut()),
            #[cfg(all(feature = "power-management", feature = "esp32s3"))]
            light_sleep: light_sleep::take(),
        })
    }

    /// Starts the executor in thread mode and never returns.
    ///
    /// All interrupts and tasks that wake the executor must run on this core.
    /// Keep the other application core parked while using this executor.
    /// With task metrics enabled, start the time driver before calling this method.
    pub fn start(&'static mut self, initialize: impl FnOnce(Spawner)) -> ! {
        let spawner = self.inner.spawner();
        let activity = ExecutorActivity::new(spawner);
        let heartbeat = ExecutorHeartbeat::new(spawner);
        initialize(spawner);

        loop {
            WORK.begin_poll();
            // SAFETY: this loop owns the executor and never polls it reentrantly.
            heartbeat.poll(|| unsafe { self.inner.poll() });
            #[cfg(all(feature = "power-management", feature = "esp32s3"))]
            if let Some(controller) = &mut self.light_sleep
                && light_sleep::try_sleep(controller, &activity)
            {
                continue;
            }
            sleep_unless_pending(&WORK, &activity);
        }
    }
}

// Sleeping without losing a wake-up.
//
// A wake-up that arrives between reading the flag and executing the wait
// instruction must not be lost, so the flag is read with interrupts masked and
// the core sleeps without unmasking them first. An interrupt raised after the
// read stays pending and ends the wait immediately; it is then serviced as
// soon as the previous mask is restored, sets the flag, and the loop polls
// again.
//
// `critical_section::with` must not be held across the wait: esp-hal's
// implementation also takes a lock that interrupt handlers take again
// (reentrantly, which leaves the interrupt level raised for the rest of the
// handler), and on the ESP32-P4 it raises the interrupt threshold so that no
// interrupt can end the wait. Only this core's interrupts are masked here, and
// the whole sequence is one assembly block so that the compiler cannot insert
// code (such as a register push) between the read and the wait.

/// Xtensa: `rsil` raises the interrupt level to 5, the level esp-hal's
/// critical section uses. `waiti 0` lowers it to 0 and sleeps in one
/// instruction, so a pending interrupt is taken at once and ends the wait.
/// `PS` is then restored in both paths.
#[cfg(target_arch = "xtensa")]
fn sleep_unless_pending(work: &WorkSignal, activity: &ExecutorActivity) {
    if work.is_pending() {
        return;
    }

    activity.measure_idle(|| {
        // SAFETY: the sequence only masks interrupts, reads one byte of a live
        // static, optionally sleeps, and restores the previous `PS` value.
        unsafe {
            core::arch::asm!(
                "rsil {state}, 5",
                "l8ui {pending}, {flag}, 0",
                "bnez {pending}, 2f",
                "waiti 0",
                "2:",
                "wsr.ps {state}",
                "rsync",
                state = out(reg) _,
                pending = out(reg) _,
                flag = in(reg) work.flag_address(),
                options(nostack),
            );
        }
    });
}

/// RISC-V: only `mstatus.MIE` is cleared (the interrupt threshold is left
/// unchanged). `wfi` still returns when an enabled interrupt is pending with
/// `MIE` clear; the interrupt is taken when `MIE` is restored.
#[cfg(target_arch = "riscv32")]
fn sleep_unless_pending(work: &WorkSignal, activity: &ExecutorActivity) {
    // Like esp-hal's `wait_for_interrupt`, do not sleep while a debugger is
    // attached: unless the wait mode is forced on, the debugger cannot access
    // memory while the core waits. This skips the wait whenever one is attached.
    if work.is_pending() || esp_hal::debugger::debugger_connected() {
        return;
    }

    activity.measure_idle(|| {
        // SAFETY: the sequence only clears `mstatus.MIE`, reads one byte of a live
        // static, optionally sleeps, and sets `MIE` again only if it was set.
        unsafe {
            core::arch::asm!(
                "csrrci {status}, mstatus, 8",
                "lbu {pending}, 0({flag})",
                "bnez {pending}, 2f",
                "wfi",
                "2:",
                "andi {status}, {status}, 8",
                "csrs mstatus, {status}",
                status = out(reg) _,
                pending = out(reg) _,
                flag = in(reg) work.flag_address(),
                options(nostack),
            );
        }
    });
}
