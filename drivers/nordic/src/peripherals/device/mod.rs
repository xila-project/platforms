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
