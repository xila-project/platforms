//! The ESP32-2432S028R, the "Cheap Yellow Display" (ESP32, 4 MB flash, no PSRAM).
// Warn on public items of this binary that nothing uses (platforms#420).
#![warn(dead_code_pub_in_binary)]
#![cfg_attr(all(target_os = "none", target_arch = "xtensa"), no_std, no_main)]

#[cfg(all(target_os = "none", target_arch = "xtensa"))]
extern crate alloc;

#[cfg(all(target_os = "none", target_arch = "xtensa"))]
mod firmware;

#[cfg(not(all(target_os = "none", target_arch = "xtensa")))]
fn main() {
    panic!("This board crate builds for its Espressif bare-metal target only.");
}
