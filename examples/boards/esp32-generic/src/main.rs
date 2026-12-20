//! ESP32 firmware for development boards with a serial console only.
// Warn on public items of this binary that nothing uses (platforms#420).
#![warn(dead_code_pub_in_binary)]
#![cfg_attr(all(target_os = "none", target_arch = "xtensa"), no_std, no_main)]

// The Wi-Fi radio build (`XILA_ESP32_RADIO_BUILD=1`) does not link with the
// WAMR engine on this chip, as on the WT32-SC01.
#[cfg(all(
    target_os = "none",
    target_arch = "xtensa",
    feature = "wifi",
    feature = "wasm-engine-wamr"
))]
compile_error!("the `wifi` and `wasm-engine-wamr` features do not link together: enable one");

#[cfg(all(target_os = "none", target_arch = "xtensa"))]
extern crate alloc;

#[cfg(all(target_os = "none", target_arch = "xtensa"))]
mod firmware;

#[cfg(not(all(target_os = "none", target_arch = "xtensa")))]
fn main() {
    panic!("This board crate builds for its Espressif bare-metal target only.");
}
