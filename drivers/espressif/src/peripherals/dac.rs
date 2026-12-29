//! Single-value DAC outputs over the esp-hal DAC driver.

use core::cell::RefCell;

use critical_section::Mutex;
use esp_hal::{
    analog::dac::{Dac, Instance},
    gpio::AnalogPin,
    peripherals::{DAC1, DAC2},
};
use io_error::Kind;
use peripherals::dac::{DacController, maximum_value};

const RESOLUTION_BITS: u8 = 8;

#[doc(hidden)]
pub trait ClonePeripheral: Sized {
    /// Creates a second token for a peripheral that has no active driver.
    ///
    /// # Safety
    ///
    /// The caller must ensure that only one token is used at a time.
    unsafe fn clone_peripheral(&self) -> Self;
}

macro_rules! impl_clone_peripheral {
    ($($peripheral:ty),+ $(,)?) => {
        $(
            impl ClonePeripheral for $peripheral {
                unsafe fn clone_peripheral(&self) -> Self {
                    unsafe { self.clone_unchecked() }
                }
            }
        )+
    };
}

impl_clone_peripheral!(DAC1<'static>, DAC2<'static>);

#[doc(hidden)]
pub trait CloneAnalogPin: AnalogPin + Sized {
    /// Creates a second token for a pin that has no active driver.
    ///
    /// # Safety
    ///
    /// The caller must ensure that only one token is used at a time.
    unsafe fn clone_analog_pin(&self) -> Self;
}

macro_rules! impl_clone_analog_pin {
    ($($pin:ty),+ $(,)?) => {
        $(
            impl CloneAnalogPin for $pin {
                unsafe fn clone_analog_pin(&self) -> Self {
                    unsafe { self.clone_unchecked() }
                }
            }
        )+
    };
}

#[cfg(feature = "esp32")]
impl_clone_analog_pin!(
    esp_hal::peripherals::GPIO25<'static>,
    esp_hal::peripherals::GPIO26<'static>,
);

#[cfg(feature = "esp32s2")]
impl_clone_analog_pin!(
    esp_hal::peripherals::GPIO17<'static>,
    esp_hal::peripherals::GPIO18<'static>,
);

struct State<T>
where
    T: Instance,
{
    channel: T,
    pin: T::Pin,
    active: Option<Dac<'static>>,
}

// SAFETY: The channel, pin, and active driver are only accessed inside the
// critical section. The stored tokens remain dormant while their driver clone
// is active. The driver is dropped before another clone is created.
unsafe impl<T> Send for State<T>
where
    T: Instance + Send,
    T::Pin: Send,
{
}

/// One esp-hal DAC channel. The output is disabled until the first value is set.
pub struct EspDac<T = DAC1<'static>>
where
    T: Instance + ClonePeripheral + 'static,
    T::Pin: CloneAnalogPin + Send + 'static,
{
    state: Mutex<RefCell<State<T>>>,
}

impl<T> EspDac<T>
where
    T: Instance + ClonePeripheral + Send + 'static,
    T::Pin: CloneAnalogPin + Send + 'static,
{
    /// Takes ownership of one DAC channel and its fixed analog pin.
    pub fn new(channel: T, pin: T::Pin) -> Self {
        Self {
            state: Mutex::new(RefCell::new(State {
                channel,
                pin,
                active: None,
            })),
        }
    }

    fn with_state<R>(&self, operation: impl FnOnce(&mut State<T>) -> R) -> R {
        critical_section::with(|section| operation(&mut self.state.borrow(section).borrow_mut()))
    }
}

impl<T> DacController for EspDac<T>
where
    T: Instance + ClonePeripheral + Send + 'static,
    T::Pin: CloneAnalogPin + Send + 'static,
{
    fn resolution_bits(&self) -> u8 {
        RESOLUTION_BITS
    }

    fn set_value(&self, value: u16) -> Result<(), Kind> {
        if value > maximum_value(RESOLUTION_BITS) {
            return Err(Kind::InvalidArgument);
        }

        self.with_state(|state| {
            if state.active.is_none() {
                // SAFETY: `active` is empty, so no driver uses these hardware
                // resources. The cloned tokens move into the new driver.
                let channel = unsafe { state.channel.clone_peripheral() };
                // SAFETY: The pin has no other active driver, for the same
                // reason as the DAC channel above.
                let pin = unsafe { state.pin.clone_analog_pin() };
                state.active = Some(Dac::new(channel, pin));
            }

            // ESP32 and ESP32-S2 use the 8-bit DAC driver.
            state
                .active
                .as_mut()
                .expect("DAC was initialized")
                .write(value as u8);
            Ok(())
        })
    }

    fn disable(&self) -> Result<(), Kind> {
        self.with_state(|state| {
            // The esp-hal driver disables the output when it is dropped. The pad
            // stays in analog mode (set by `Dac::new`), so after `disable` it is
            // high impedance: the DAC channel is powered down and no output
            // driver remains on the pad. The next `set_value` re-enables the
            // channel.
            drop(state.active.take());
            Ok(())
        })
    }
}
