//! Espressif's ESP32-P4X-Function-EV-Board (chip revision v3.0 or later, 16 MB flash).
// Warn on public items of this binary that nothing uses (platforms#420).
#![warn(dead_code_pub_in_binary)]
#![cfg_attr(all(target_os = "none", target_arch = "riscv32"), no_std, no_main)]

#[cfg(all(target_os = "none", target_arch = "riscv32"))]
mod firmware;

#[cfg(not(all(target_os = "none", target_arch = "riscv32")))]
fn main() {
    panic!("This board crate builds for its Espressif bare-metal target only.");
}
