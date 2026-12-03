//! Nordic implementations of the Core peripheral contracts.

#[cfg(all(target_arch = "arm", target_os = "none"))]
mod device;
mod logic;

#[cfg(all(target_arch = "arm", target_os = "none"))]
pub use device::{NordicAdc, NordicI2c, NordicPwm, NordicSpi, NordicUart};
