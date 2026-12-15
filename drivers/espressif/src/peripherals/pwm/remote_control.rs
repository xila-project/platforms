//! A hardware PWM output on the ESP32-P4 remote control peripheral (issue 337).

use alloc::boxed::Box;
use core::{
    cell::RefCell,
    future::{Future, poll_fn},
    pin::Pin,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    task::{Context, Poll, Waker},
};
use critical_section::Mutex;
use embedded_hal::pwm::{ErrorType, SetDutyCycle};
use esp_hal::{
    Blocking,
    gpio::{Level, interconnect::PeripheralOutput},
    peripherals::RMT_CH0,
    rmt::{LoopMode, PulseCode, Rmt, TxChannel, TxConfig},
    time::Rate,
};
use peripherals::pwm::{Capabilities, ChannelCapabilities, ChannelId, Error, PwmController};

mod pulse;
use pulse::{FAST_HZ, MAXIMUM_DUTY, MAXIMUM_HZ, MINIMUM_HZ, SLOW_HZ, Settings};

// Only the owner of the unique RMT_CH0 token writes these slots. Zero is never
// a valid pulse. Each update consumes the slots before returning.
static NEXT_PULSE: AtomicU32 = AtomicU32::new(0);
static NEXT_SLOW: AtomicBool = AtomicBool::new(false);

async fn next_pulse() -> (PulseCode, bool) {
    poll_fn(|_| match NEXT_PULSE.swap(0, Ordering::Relaxed) {
        0 => Poll::Pending,
        code => Poll::Ready((PulseCode::from(code), NEXT_SLOW.load(Ordering::Relaxed))),
    })
    .await
}

fn configuration(slow: bool, idle: Level) -> TxConfig {
    TxConfig::default()
        .with_tick_rate(Rate::from_hz(if slow { SLOW_HZ } else { FAST_HZ }))
        .with_idle_level(idle)
}

// The loop guard borrows its channel. Keep both in one pinned frame, allocated
// once at startup. Each poll replaces one waveform and parks at the next wait.
// Hardware repeats the pulse without an executor task or timer interrupts.
// Between the stop and the restart the pin takes the idle level. It is the
// first level of the next pulse, so a constant output does not drop (issue 337).
async fn drive(mut channel: TxChannel<'static, Blocking>) -> Result<(), Error> {
    let (mut pulse, mut slow) = next_pulse().await;
    loop {
        channel
            .apply_config(&configuration(slow, pulse.level1()))
            .map_err(|_| Error::Other)?;
        let transmission = channel
            .transmit_loop(&[pulse], LoopMode::Infinite)
            .map_err(|_| Error::Other)?;
        (pulse, slow) = next_pulse().await;
        transmission.stop().map_err(|_| Error::Other)?;
    }
}

struct State {
    driver: Option<Pin<Box<dyn Future<Output = Result<(), Error>> + Send>>>,
    settings: Settings,
    reserved: bool,
}

impl State {
    fn update(&mut self, change: impl FnOnce(&mut Settings)) -> Result<(), Error> {
        let driver = self.driver.as_mut().ok_or(Error::Other)?;
        let mut settings = self.settings;
        change(&mut settings);
        let [(first, start), (second, end)] = settings.parts();
        let pulse = PulseCode::new(Level::from(first), start, Level::from(second), end);
        NEXT_SLOW.store(settings.slow, Ordering::Relaxed);
        NEXT_PULSE.store(pulse.into(), Ordering::Relaxed);
        if driver
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_ready()
        {
            self.driver = None;
            return Err(Error::Other);
        }
        self.settings = settings;
        Ok(())
    }
}

/// One independent output on RMT channel zero.
pub struct EspPwm(Mutex<RefCell<State>>);

impl EspPwm {
    pub fn new(
        peripheral: &'static Rmt<'static, Blocking>,
        channel: RMT_CH0<'static>,
        pin: impl PeripheralOutput<'static>,
    ) -> Result<Self, Error> {
        let mut channel = peripheral
            .tx_channel(channel, configuration(true, Level::Low))
            .map_err(|_| Error::Unsupported)?
            .with_pin(pin);
        // Both tick rates must be reachable from the group clock.
        if channel.tick_rate() != Rate::from_hz(SLOW_HZ) {
            return Err(Error::Unsupported);
        }
        channel
            .apply_config(&configuration(false, Level::Low))
            .map_err(|_| Error::Unsupported)?;
        if channel.tick_rate() != Rate::from_hz(FAST_HZ) {
            return Err(Error::Unsupported);
        }
        Ok(Self(Mutex::new(RefCell::new(State {
            driver: Some(Box::pin(drive(channel))),
            settings: Settings {
                ticks: (FAST_HZ / 1_000) as u16,
                slow: false,
                duty: 0,
                enabled: true,
                inverted: false,
            },
            reserved: false,
        }))))
    }

    fn with_state<T>(&self, operation: impl FnOnce(&mut State) -> T) -> T {
        critical_section::with(|section| operation(&mut self.0.borrow(section).borrow_mut()))
    }
}

fn validate(channel: ChannelId) -> Result<(), Error> {
    if channel.index() == 0 {
        Ok(())
    } else {
        Err(Error::InvalidChannel)
    }
}

impl PwmController for EspPwm {
    type Channel<'a> = EspPwmChannel<'a>;

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            channel_count: 1,
            min_frequency_hz: MINIMUM_HZ,
            max_frequency_hz: MAXIMUM_HZ,
            max_duty_cycle: MAXIMUM_DUTY,
        }
    }

    fn channel_capabilities(&self, _: ChannelId) -> ChannelCapabilities {
        ChannelCapabilities {
            enable: true,
            polarity: true,
            ..ChannelCapabilities::default()
        }
    }

    fn open(&self, channel: ChannelId) -> Result<Self::Channel<'_>, Error> {
        validate(channel)?;
        if self.with_state(|state| core::mem::replace(&mut state.reserved, true)) {
            return Err(Error::Busy);
        }
        Ok(EspPwmChannel(self))
    }

    fn set_frequency(&self, channel: ChannelId, frequency_hz: u32) -> Result<(), Error> {
        validate(channel)?;
        let (ticks, slow) = Settings::period(frequency_hz).ok_or(Error::InvalidFrequency)?;
        self.with_state(|state| {
            state.update(|settings| {
                settings.ticks = ticks;
                settings.slow = slow;
            })
        })
    }

    fn frequency_hz(&self, channel: ChannelId) -> Result<u32, Error> {
        validate(channel)?;
        Ok(self.with_state(|state| state.settings.frequency_hz()))
    }

    fn set_enabled(&self, channel: ChannelId, enabled: bool) -> Result<(), Error> {
        validate(channel)?;
        self.with_state(|state| state.update(|settings| settings.enabled = enabled))
    }

    fn set_inverted(&self, channel: ChannelId, inverted: bool) -> Result<(), Error> {
        validate(channel)?;
        self.with_state(|state| state.update(|settings| settings.inverted = inverted))
    }
}

pub struct EspPwmChannel<'a>(&'a EspPwm);

impl Drop for EspPwmChannel<'_> {
    fn drop(&mut self) {
        self.0.with_state(|state| state.reserved = false);
    }
}

impl ErrorType for EspPwmChannel<'_> {
    type Error = Error;
}

impl SetDutyCycle for EspPwmChannel<'_> {
    fn max_duty_cycle(&self) -> u16 {
        MAXIMUM_DUTY
    }

    fn set_duty_cycle(&mut self, duty: u16) -> Result<(), Error> {
        if duty > MAXIMUM_DUTY {
            return Err(Error::InvalidDuty);
        }
        self.0
            .with_state(|state| state.update(|settings| settings.duty = duty))
    }
}
