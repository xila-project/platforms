//! ESP32-C3 firmware for the Espressif DevKitM-1.
#![cfg_attr(all(target_os = "none", target_arch = "riscv32"), no_std, no_main)]

#[cfg(all(target_os = "none", target_arch = "riscv32"))]
mod firmware;

#[cfg(not(all(target_os = "none", target_arch = "riscv32")))]
fn main() {
    panic!("This board crate builds for its Espressif bare-metal target only.");
}
