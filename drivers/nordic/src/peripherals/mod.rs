//! Nordic implementations of the Core peripheral contracts.

#[cfg(all(target_arch = "arm", target_os = "none"))]
mod device;
mod logic;
#[cfg(all(target_arch = "arm", target_os = "none", feature = "one_wire"))]
pub mod one_wire;

#[cfg(all(target_arch = "arm", target_os = "none"))]
pub use device::{NordicAdc, NordicI2c, NordicPwm, NordicSpi};
#[cfg(all(target_arch = "arm", target_os = "none", feature = "uart"))]
pub use device::{NordicUart, NordicUartInterrupt};
