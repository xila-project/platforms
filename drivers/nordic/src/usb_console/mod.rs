//! The USB CDC-ACM serial console of `drivers/shared`, on the nRF52840 USB
//! device controller.

#[cfg(all(feature = "usb-console", target_arch = "arm", target_os = "none"))]
mod device;
#[cfg(all(feature = "usb-console", target_arch = "arm", target_os = "none"))]
pub use device::*;
