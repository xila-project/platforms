mod adc;
mod i2c;
mod pwm;
mod spi;
#[cfg(feature = "uart")]
mod uart;

pub use adc::NordicAdc;
pub use i2c::NordicI2c;
pub use pwm::NordicPwm;
pub use spi::NordicSpi;
#[cfg(feature = "uart")]
pub use uart::{NordicUart, NordicUartInterrupt};

use core::{
    cell::RefCell,
    ops::{Deref, DerefMut},
};
use critical_section::Mutex;

/// Holds a driver that one caller can use at a time. Transfers run with interrupts enabled.
struct Exclusive<T>(Mutex<RefCell<Option<T>>>);

impl<T> Exclusive<T> {
    fn new(driver: T) -> Self {
        Self(Mutex::new(RefCell::new(Some(driver))))
    }

    fn take(&self) -> Option<Lease<'_, T>> {
        let driver = critical_section::with(|section| self.0.borrow(section).borrow_mut().take())?;
        Some(Lease {
            owner: self,
            value: Some(driver),
        })
    }
}

struct Lease<'a, T> {
    owner: &'a Exclusive<T>,
    value: Option<T>,
}

impl<T> Deref for Lease<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value.as_ref().unwrap()
    }
}

impl<T> DerefMut for Lease<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.value.as_mut().unwrap()
    }
}

impl<T> Drop for Lease<'_, T> {
    fn drop(&mut self) {
        critical_section::with(|section| {
            *self.owner.0.borrow(section).borrow_mut() = self.value.take();
        });
    }
}
