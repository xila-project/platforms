//! Single-channel PWM over the esp-hal low-speed LEDC driver.

mod logic;

use alloc::boxed::Box;
use core::cell::RefCell;

use critical_section::Mutex;
use embedded_hal::pwm::{ErrorType, SetDutyCycle};
use esp_hal::{
    gpio::{DriveMode, interconnect::PeripheralOutput},
    ledc::{
        LSGlobalClkSource, Ledc, LowSpeed,
        channel::{self, Channel, ChannelIFace},
        timer::{self, Timer, TimerIFace},
    },
    peripherals::LEDC,
    time::Rate,
};
use peripherals::pwm::{Capabilities, ChannelCapabilities, ChannelId, Error, PwmController};

use self::logic::{DUTY_BITS, MAXIMUM_DUTY, Reservation, hardware_duty};

const INITIAL_FREQUENCY: u32 = 1_000;
const MINIMUM_FREQUENCY: u32 = 200;
const MAXIMUM_FREQUENCY: u32 = 20_000;

/// The display backlight owns timer 0 and channel 0 on boards that use it.
pub const BACKLIGHT_TIMER: timer::Number = timer::Number::Timer0;
pub const BACKLIGHT_CHANNEL: channel::Number = channel::Number::Channel0;

const OUTPUT_TIMER: timer::Number = timer::Number::Timer1;
const OUTPUT_CHANNEL: channel::Number = channel::Number::Channel1;
const _: () = assert!(OUTPUT_TIMER as u8 != BACKLIGHT_TIMER as u8);
const _: () = assert!(OUTPUT_CHANNEL as u8 != BACKLIGHT_CHANNEL as u8);

const DUTY_RESOLUTION: timer::config::Duty = timer::config::Duty::Duty10Bit;
const _: () = assert!(DUTY_RESOLUTION as u8 == DUTY_BITS);

struct State {
    channel: Channel<'static, LowSpeed>,
    timer: Timer<'static, LowSpeed>,
    frequency_hz: u32,
    reservation: Reservation,
    duty: u16,
    enabled: bool,
}

// SAFETY: the channel refers to an immutable timer for duty and timer number.
// All accesses to the channel and the mutable timer go through the same
// critical section. No handle or timer reference can escape that section.
unsafe impl Send for State {}

/// Initializes LEDC once, before creating the backlight and PWM outputs.
pub fn initialize(ledc: LEDC<'static>) -> Ledc<'static> {
    let mut ledc = Ledc::new(ledc);
    ledc.set_global_slow_clock(LSGlobalClkSource::APBClk);
    ledc
}

/// A free LEDC output on timer 1 and channel 1.
pub struct EspPwm {
    state: Mutex<RefCell<State>>,
}

impl EspPwm {
    /// Connects the PWM output to `pin` and starts it at zero duty.
    ///
    /// Start the backlight before passing its LEDC instance here.
    pub fn new(ledc: Ledc<'static>, pin: impl PeripheralOutput<'static>) -> Result<Self, Error> {
        let timer = ledc.timer::<LowSpeed>(OUTPUT_TIMER);
        // esp-hal's channel holds an immutable reference to the timer. It uses
        // only its number and duty resolution, which stay constant. The state
        // holds a second handle to the same hardware timer to change frequency.
        let mut channel_timer = ledc.timer::<LowSpeed>(OUTPUT_TIMER);
        configure_timer(&mut channel_timer, INITIAL_FREQUENCY)?;
        let channel_timer = Box::leak(Box::new(channel_timer));
        let mut channel = ledc.channel(OUTPUT_CHANNEL, pin);
        channel
            .configure(channel::config::Config {
                timer: channel_timer,
                duty_pct: 0,
                drive_mode: DriveMode::PushPull,
            })
            .map_err(|_| Error::Other)?;

        Ok(Self {
            state: Mutex::new(RefCell::new(State {
                channel,
                timer,
                frequency_hz: INITIAL_FREQUENCY,
                reservation: Reservation::default(),
                duty: 0,
                enabled: true,
            })),
        })
    }

    fn with_state<T>(&self, operation: impl FnOnce(&mut State) -> T) -> T {
        critical_section::with(|section| operation(&mut self.state.borrow(section).borrow_mut()))
    }
}

impl PwmController for EspPwm {
    type Channel<'a> = EspPwmChannel<'a>;

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            channel_count: 1,
            min_frequency_hz: MINIMUM_FREQUENCY,
            max_frequency_hz: MAXIMUM_FREQUENCY,
            max_duty_cycle: MAXIMUM_DUTY,
        }
    }

    fn channel_capabilities(&self, _: ChannelId) -> ChannelCapabilities {
        ChannelCapabilities {
            enable: true,
            ..ChannelCapabilities::default()
        }
    }

    fn set_enabled(&self, channel: ChannelId, enabled: bool) -> Result<(), Error> {
        check_channel(channel)?;
        self.with_state(|state| {
            let duty = if enabled { state.duty } else { 0 };
            state
                .channel
                .set_duty_cycle(duty)
                .map_err(|_| Error::Other)?;
            state.enabled = enabled;
            Ok(())
        })
    }

    fn open(&self, channel: ChannelId) -> Result<Self::Channel<'_>, Error> {
        check_channel(channel)?;
        if !self.with_state(|state| state.reservation.acquire()) {
            return Err(Error::Busy);
        }
        Ok(EspPwmChannel(self))
    }

    fn set_frequency(&self, channel: ChannelId, frequency_hz: u32) -> Result<(), Error> {
        check_channel(channel)?;
        if !(MINIMUM_FREQUENCY..=MAXIMUM_FREQUENCY).contains(&frequency_hz) {
            return Err(Error::InvalidFrequency);
        }
        self.with_state(|state| {
            configure_timer(&mut state.timer, frequency_hz)?;
            state.frequency_hz = frequency_hz;
            Ok(())
        })
    }

    fn frequency_hz(&self, channel: ChannelId) -> Result<u32, Error> {
        check_channel(channel)?;
        Ok(self.with_state(|state| state.frequency_hz))
    }
}

fn check_channel(channel: ChannelId) -> Result<(), Error> {
    if channel.index() == 0 {
        Ok(())
    } else {
        Err(Error::InvalidChannel)
    }
}

fn configure_timer(timer: &mut Timer<'static, LowSpeed>, frequency_hz: u32) -> Result<(), Error> {
    timer
        .configure(timer::config::Config {
            duty: DUTY_RESOLUTION,
            clock_source: timer::LSClockSource::APBClk,
            frequency: Rate::from_hz(frequency_hz),
        })
        .map_err(|_| Error::InvalidFrequency)
}

/// An exclusive handle to the PWM output.
pub struct EspPwmChannel<'a>(&'a EspPwm);

impl Drop for EspPwmChannel<'_> {
    fn drop(&mut self) {
        self.0.with_state(|state| state.reservation.release());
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
        let duty = hardware_duty(duty).ok_or(Error::InvalidDuty)?;
        self.0.with_state(|state| {
            if state.enabled {
                state
                    .channel
                    .set_duty_cycle(duty)
                    .map_err(|_| Error::Other)?;
            }
            state.duty = duty;
            Ok(())
        })
    }
}
