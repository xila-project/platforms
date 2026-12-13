//! A partition of the QSPI flash of the RP2350 as a block device for LittleFS.

pub mod logic;
pub use logic::*;

#[cfg(all(target_arch = "arm", target_os = "none"))]
mod device;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub use device::*;
