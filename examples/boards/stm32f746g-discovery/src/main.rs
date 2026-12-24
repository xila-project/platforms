//! Xila on the STM32F746G-DISCO: a headless system behind the virtual serial
//! port of the ST-LINK, with its root file system in the QSPI flash.
// Warn on public items of this binary that nothing uses (platforms#420).
#![warn(dead_code_pub_in_binary)]
#![cfg_attr(all(target_arch = "arm", target_os = "none"), no_std, no_main)]

#[cfg(all(target_arch = "arm", target_os = "none"))]
mod board;
#[cfg(all(feature = "code_store", target_arch = "arm", target_os = "none"))]
mod code_store;
#[cfg(all(feature = "test-code-store", target_arch = "arm", target_os = "none"))]
mod code_store_test;
#[cfg(all(target_arch = "arm", target_os = "none"))]
mod firmware;

#[cfg(not(all(target_arch = "arm", target_os = "none")))]
fn main() {
    panic!("This firmware only runs on the STM32F746G-DISCO.");
}
