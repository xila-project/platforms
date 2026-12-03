use core::sync::atomic::{AtomicBool, Ordering};
use embassy_nrf::{
    Peri,
    gpio::Pin,
    pwm::{DutyCycle, Instance, Prescaler, SimpleConfig, SimplePwm},
};
use embedded_hal::pwm::{ErrorType, SetDutyCycle};
use peripherals::pwm::{Capabilities, ChannelId, Error, PwmController};

use super::{
    super::logic::{PWM_MAX_DUTY, PWM_MAX_FREQUENCY_HZ, PWM_MIN_FREQUENCY_HZ, PwmPeriod},
    Exclusive,
};

struct Output {
    driver: SimplePwm<'static>,
    period: PwmPeriod,
    duty: u16,
}

/// One PWM output with its own hardware counter and frequency.
pub struct NordicPwm {
    output: Exclusive<Output>,
    reserved: AtomicBool,
}

impl NordicPwm {
    pub fn new(
        instance: Peri<'static, impl Instance>,
        pin: Peri<'static, impl Pin>,
        frequency_hz: u32,
    ) -> Result<Self, Error> {
        let period = PwmPeriod::from_frequency(frequency_hz)?;
        let mut configuration = SimpleConfig::default();
        configuration.prescaler = prescaler(period);
        configuration.max_duty = period.top;
        let mut driver = SimplePwm::new_1ch(instance, pin, &configuration);
        driver.set_duty(0, DutyCycle::inverted(0));
        Ok(Self {
            output: Exclusive::new(Output {
                driver,
                period,
                duty: 0,
            }),
            reserved: AtomicBool::new(false),
        })
    }
}

impl PwmController for NordicPwm {
    type Channel<'a> = NordicPwmChannel<'a>;

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            channel_count: 1,
            min_frequency_hz: PWM_MIN_FREQUENCY_HZ,
            max_frequency_hz: PWM_MAX_FREQUENCY_HZ,
            max_duty_cycle: PWM_MAX_DUTY,
        }
    }

    fn open(&self, channel: ChannelId) -> Result<Self::Channel<'_>, Error> {
        validate_channel(channel)?;
        self.reserved
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map_err(|_| Error::Busy)?;
        Ok(NordicPwmChannel(self))
    }

    fn set_frequency(&self, channel: ChannelId, frequency_hz: u32) -> Result<(), Error> {
        validate_channel(channel)?;
        let period = PwmPeriod::from_frequency(frequency_hz)?;
        let mut output = self.output.take().ok_or(Error::Busy)?;
        let compare = period.compare(output.duty);
        output.driver.set_prescaler(prescaler(period));
        output.driver.set_max_duty(period.top);
        output.driver.set_duty(0, DutyCycle::inverted(compare));
        output.period = period;
        Ok(())
    }

    fn frequency_hz(&self, channel: ChannelId) -> Result<u32, Error> {
        validate_channel(channel)?;
        Ok(self.output.take().ok_or(Error::Busy)?.period.frequency_hz())
    }
}

pub struct NordicPwmChannel<'a>(&'a NordicPwm);

impl Drop for NordicPwmChannel<'_> {
    fn drop(&mut self) {
        self.0.reserved.store(false, Ordering::Release);
    }
}

impl ErrorType for NordicPwmChannel<'_> {
    type Error = Error;
}

impl SetDutyCycle for NordicPwmChannel<'_> {
    fn max_duty_cycle(&self) -> u16 {
        PWM_MAX_DUTY
    }

    fn set_duty_cycle(&mut self, duty: u16) -> Result<(), Error> {
        let mut output = self.0.output.take().ok_or(Error::Busy)?;
        let compare = output.period.compare(duty);
        output.driver.set_duty(0, DutyCycle::inverted(compare));
        output.duty = duty;
        Ok(())
    }
}

fn validate_channel(channel: ChannelId) -> Result<(), Error> {
    if channel.index() == 0 {
        Ok(())
    } else {
        Err(Error::InvalidChannel)
    }
}

fn prescaler(period: PwmPeriod) -> Prescaler {
    [
        Prescaler::Div1,
        Prescaler::Div2,
        Prescaler::Div4,
        Prescaler::Div8,
        Prescaler::Div16,
        Prescaler::Div32,
        Prescaler::Div64,
        Prescaler::Div128,
    ][usize::from(period.prescaler_shift)]
}
