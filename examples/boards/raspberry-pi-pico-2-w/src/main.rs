//! Xila on the Raspberry Pi Pico 2 W: a headless system behind the USB serial
//! port (or UART0), with its root file system in the QSPI flash.
// Warn on public items of this binary that nothing uses (platforms#420).
#![warn(dead_code_pub_in_binary)]
#![cfg_attr(all(target_arch = "arm", target_os = "none"), no_std, no_main)]

#[cfg(all(target_arch = "arm", target_os = "none"))]
mod board;
#[cfg(all(target_arch = "arm", target_os = "none"))]
mod firmware;

#[cfg(not(all(target_arch = "arm", target_os = "none")))]
fn main() {
    panic!("This example only runs on the Raspberry Pi Pico 2 W.");
}
