use core::{arch::asm, cell::Cell};

use critical_section::Mutex;
use esp_hal::{
    peripherals::LPWR,
    rtc_cntl::{
        WakeupSource,
        sleep::{LightSleep, LowPower, RtcSleepConfig},
        wakeup_cause,
    },
    time::{Duration, Instant},
};
use peripherals::power::{SleepController, WakeReason};
use task::{
    metrics::ExecutorActivity,
    power::{self, IdleState, Policy},
};

use crate::{console::UsbSerialHost, executor::work_is_pending, time};

static CONTROLLER: Mutex<Cell<Option<EspressifSleep>>> = Mutex::new(Cell::new(None));

pub(crate) struct EspressifSleep {
    low_power: LowPower<'static>,
    usb_host: Option<UsbSerialHost>,
}

const MINIMUM_RESIDENCY: u64 = 20_000;

/// The analog-to-digital converters on the internal analog bus. They have the
/// registers 0 to 7.
const CONVERTER_BLOCK: u8 = 0x69;
const CONVERTER_HOST: u8 = 1;

unsafe extern "C" {
    fn rom_i2c_readReg(block: u8, host: u8, register: u8) -> u8;
    fn rom_i2c_writeReg(block: u8, host: u8, register: u8, value: u8);
}

impl SleepController for EspressifSleep {
    fn microseconds_until_next_timer(&self) -> u64 {
        time::microseconds_until_next_timer()
    }

    fn minimum_residency_microseconds(&self) -> u64 {
        MINIMUM_RESIDENCY
    }

    fn light_sleep(&mut self) -> WakeReason {
        let start = Instant::now();
        let remaining = self.microseconds_until_next_timer();
        if remaining == 0 || remaining == u64::MAX {
            return WakeReason::Unknown;
        }
        let deadline =
            start + Duration::from_micros(remaining.min(time::MAXIMUM_ALARM_MICROSECONDS));
        let can_sleep = if self.usb_host.is_some() {
            may_sleep_with_usb_serial
        } else {
            may_sleep
        };
        self.low_power.set_wakeup_deadline(deadline);
        // Restore the analog settings after light sleep, as ESP-IDF v5.5 does
        // (`components/esp_hw_support/sleep_modes.c`). esp-hal 1.3.0 does not.
        // SAFETY: the functions are in the ROM of the chip. The interrupts are
        // masked and the radio is off, so no other code uses the bus.
        let settings: [u8; 8] = core::array::from_fn(|register| unsafe {
            rom_i2c_readReg(CONVERTER_BLOCK, CONVERTER_HOST, register as u8)
        });
        let result = self
            .low_power
            .sleep_light_if(RtcSleepConfig::default(), can_sleep);
        for (register, value) in settings.into_iter().enumerate() {
            // SAFETY: as for the read above.
            unsafe { rom_i2c_writeReg(CONVERTER_BLOCK, CONVERTER_HOST, register as u8, value) };
        }
        let wake = wakeup_cause();
        self.low_power.clear_wakeup_deadline();
        // esp-hal updates the system counter. The old comparator can miss
        // equality against that counter, so process the timer queue now.
        time::resume_after_light_sleep();

        // The HAL also reports Ended for a hardware rejection. The timer is
        // the only armed source in this step. Count it once the deadline
        // passed and the hardware reports a timer wake.
        if result == LightSleep::Ended
            && Instant::now() >= deadline
            && wake.contains(WakeupSource::Timer)
        {
            WakeReason::Timer
        } else {
            WakeReason::Unknown
        }
    }
}

/// Give the idle executor the low-power controller before starting it.
pub fn initialize(peripheral: LPWR<'static>, usb_serial_console: bool) {
    critical_section::with(|section| {
        let previous = CONTROLLER.borrow(section).replace(Some(EspressifSleep {
            low_power: LowPower::new(peripheral),
            usb_host: usb_serial_console.then(UsbSerialHost::new),
        }));
        assert!(
            previous.is_none(),
            "the light sleep controller is already initialized"
        );
    });
}

pub(crate) fn take() -> Option<EspressifSleep> {
    critical_section::with(|section| CONTROLLER.borrow(section).take())
}

pub(crate) fn try_sleep(controller: &mut EspressifSleep, activity: &ExecutorActivity) -> bool {
    if let Some(host) = &mut controller.usb_host {
        host.update();
    }
    if power::policy() == Policy::Disabled || work_is_pending() {
        return false;
    }

    activity.measure_idle(|| {
        let interrupt_state: u32;
        // SAFETY: restore the processor status on this core before leaving
        // the idle attempt. Do not hold the multicore critical section
        // while esp-hal parks the other core.
        unsafe {
            asm!("rsil {state}, 5", state = out(reg) interrupt_state, options(nostack));
        }
        let slept = try_sleep_masked(controller);
        // SAFETY: restore the processor status saved above on this core.
        unsafe {
            asm!("wsr.ps {state}", "rsync", state = in(reg) interrupt_state, options(nostack));
        }
        slept
    })
}

fn try_sleep_masked(controller: &mut EspressifSleep) -> bool {
    let remaining = controller.microseconds_until_next_timer();
    // This board has no source other than the timer in this step.
    if remaining == u64::MAX
        || work_or_interrupt_pending()
        || power::select_idle_state(remaining, controller.minimum_residency_microseconds())
            != IdleState::LightSleep
    {
        return false;
    }

    let start = Instant::now();
    let reason = controller.light_sleep();
    if reason == WakeReason::Unknown {
        return false;
    }
    power::record_light_sleep(start.elapsed().as_micros(), reason);
    true
}

fn work_or_interrupt_pending() -> bool {
    let pending: u32;
    let enabled: u32;
    // SAFETY: these instructions only read interrupt state on this core.
    unsafe {
        asm!(
            "rsr.interrupt {pending}",
            "rsr.intenable {enabled}",
            pending = out(reg) pending,
            enabled = out(reg) enabled,
            options(nostack),
        );
    }
    pending & enabled != 0 || work_is_pending()
}

fn may_sleep() -> bool {
    // The HAL parked the other core before calling this function. Check
    // the policy and locks again without taking a cross-core lock.
    !work_or_interrupt_pending() && power::select_idle_state(u64::MAX, 0) == IdleState::LightSleep
}

fn may_sleep_with_usb_serial() -> bool {
    may_sleep() && !UsbSerialHost::frame_pending()
}
