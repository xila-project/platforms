//! Runtime drivers of Xila for the Raspberry Pi RP2350, on `embassy-rp`.
//!
//! The chip-independent parts come from `drivers/shared`: the Cortex-M
//! executor, the heap manager and the serial console. This crate adds what is
//! specific to the RP2350: the USB and UART transports of the console, the
//! true random number generator, the flash partition for LittleFS, the
//! watchdog and the resets.
#![no_std]
#![cfg(any(all(target_arch = "arm", target_os = "none"), test))]

#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod console;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod executor;
pub mod flash;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod memory;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod random;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod reset;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod time;
#[cfg(all(feature = "watchdog", target_arch = "arm", target_os = "none"))]
pub mod watchdog;

#[cfg(all(target_arch = "arm", target_os = "none"))]
pub extern crate memory as memory_exported;

#[cfg(all(test, not(target_os = "none")))]
extern crate std;
