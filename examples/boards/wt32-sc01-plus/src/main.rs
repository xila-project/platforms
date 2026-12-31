//! Wireless-Tag's WT32-SC01 Plus (ESP32-S3, 16 MB flash, 2 MB PSRAM).
// Warn on public items of this binary that nothing uses (platforms#420).
#![warn(dead_code_pub_in_binary)]
#![cfg_attr(all(target_os = "none", target_arch = "xtensa"), no_std, no_main)]

// This board adds its PSRAM to the heap, so the build must keep the
// compare-and-set instruction away from it. The board build passes
// `-C target-feature=-s32c1i` (tools/dev/build_espressif_image.sh, which also
// keeps the interrupt context of xtensa-lx-rt compatible with the precompiled
// Wi-Fi library, platforms#208). Without the flag the compiler emits the
// instruction inline, for PSRAM addresses too, where nothing assures that it
// is atomic.
#[cfg(all(target_os = "none", target_arch = "xtensa", target_feature = "s32c1i"))]
compile_error!(
    "build this board with tools/dev/build_espressif_image.sh: its heap holds PSRAM, \
     so the compare-and-set instruction must be disabled"
);

#[cfg(all(target_os = "none", target_arch = "xtensa"))]
extern crate alloc;

#[cfg(all(target_os = "none", target_arch = "xtensa"))]
mod hardware;
#[cfg(all(target_os = "none", target_arch = "xtensa"))]
mod product;

#[cfg(not(all(target_os = "none", target_arch = "xtensa")))]
fn main() {
    panic!("This board crate builds for its Espressif bare-metal target only.");
}
