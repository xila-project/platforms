//! Drivers for the STMicroelectronics STM32 microcontrollers.
//!
//! The board crate owns the pins and the clock tree. These drivers take the
//! configured peripherals.
#![no_std]
#![cfg(any(all(target_arch = "arm", target_os = "none"), test))]

extern crate alloc;

pub mod block_device;
pub mod console;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod executor;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod memory;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod memory_protection;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod n25q128a;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod power;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod random;
#[cfg(all(target_arch = "arm", target_os = "none"))]
pub mod time;
#[cfg(all(feature = "watchdog", target_arch = "arm", target_os = "none"))]
pub mod watchdog;

#[cfg(all(target_arch = "arm", target_os = "none"))]
pub extern crate memory as memory_exported;

#[cfg(all(test, not(target_os = "none")))]
extern crate std;
