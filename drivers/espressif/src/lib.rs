//! Espressif platform drivers over esp-hal, for the whole ESP32 family.
//!
//! Select the chip with exactly one Cargo feature (`esp32`, `esp32c2`, `esp32c3`,
//! `esp32c5`, `esp32c6`, `esp32c61`, `esp32h2`, `esp32p4`, `esp32s2`, `esp32s3`
//! or `esp32s31`). Without one, or on a host target, the crate is empty.
//!
//! The optional `console`, `executor`, `power`, `random` and `time` features
//! provide the shell's runtime drivers. The `sd-card` feature adds a microSD
//! card on the ESP32-S3. `usb-serial` provides a CDC-ACM console on the USB OTG
//! controller. `usb-human-interface` adds a keyboard, media remote, mouse and
//! system control to that device. Initialize the time driver before
//! starting the executor. Run the executor, console and timer on the same core.
//!
//! The optional `executable-memory` feature provides executable memory for the
//! native loader on the ESP32-C5, C6, C61, H2, P4, S2 and S3. The other chips
//! cannot run native images: the `executable_memory` module documents why.
//!
//! # Firmware requirements
//!
//! - **Critical section**: the drivers and memory manager use `critical-section`,
//!   so the firmware must link an implementation (for example by enabling
//!   `esp-hal`'s `rt` feature).
//! - **Atomic operations on ESP32 and ESP32-S3**: build with
//!   `-C target-feature=-s32c1i`. The compare-and-set instruction is not
//!   supported on PSRAM, so the [`atomics`] module provides the atomic
//!   operations and keeps the instruction away from PSRAM. The
//!   `xtensa-esp32-none-elf` target carries the flag in `.cargo/config.toml`.
//!   On the ESP32-S3, the boards that add PSRAM to the heap carry it in the
//!   board build (`tools/dev/build_espressif_image.sh`), which also keeps the
//!   interrupt context compatible with the precompiled Wi-Fi library
//!   (platforms#208).
//! - **Atomic compare-and-swap on ESP32-C2, ESP32-C3 and ESP32-S2**: Xila Core
//!   uses `portable-atomic` / `portable-atomic-util` without selecting a backend.
//!   `esp-hal`'s `esp32c2`, `esp32c3` and `esp32s2` chip features already enable
//!   `portable-atomic/unsafe-assume-single-core`, so firmware using this crate
//!   gets a working backend automatically and must not also enable
//!   `portable-atomic/critical-section` (which `portable-atomic` rejects when
//!   combined with `unsafe-assume-single-core`).
#![no_std]
// The console, the crash backtrace, the executor, the executable memory
// barrier and the ESP32 and ESP32-S3 atomic operations use Xtensa inline
// assembly, which is still unstable; the `esp` toolchain allows it, as for
// esp-hal and esp-sync.
#![cfg_attr(
    all(
        target_arch = "xtensa",
        any(
            feature = "console",
            feature = "crash",
            feature = "esp32",
            feature = "esp32s3",
            feature = "executor",
            feature = "executable-memory"
        )
    ),
    feature(asm_experimental_arch)
)]
#![cfg(all(
    any(target_arch = "xtensa", target_arch = "riscv32"),
    any(
        feature = "esp32",
        feature = "esp32c2",
        feature = "esp32c3",
        feature = "esp32c5",
        feature = "esp32c6",
        feature = "esp32c61",
        feature = "esp32h2",
        feature = "esp32p4",
        feature = "esp32s2",
        feature = "esp32s3",
        feature = "esp32s31",
    )
))]

#[cfg(any(
    feature = "adc",
    feature = "console",
    feature = "i2s",
    feature = "pwm",
    feature = "sd-card",
    feature = "speaker",
    feature = "usb-serial",
))]
extern crate alloc;

const SELECTED_CHIPS: u8 = cfg!(feature = "esp32") as u8
    + cfg!(feature = "esp32c2") as u8
    + cfg!(feature = "esp32c3") as u8
    + cfg!(feature = "esp32c5") as u8
    + cfg!(feature = "esp32c6") as u8
    + cfg!(feature = "esp32c61") as u8
    + cfg!(feature = "esp32h2") as u8
    + cfg!(feature = "esp32p4") as u8
    + cfg!(feature = "esp32s2") as u8
    + cfg!(feature = "esp32s3") as u8
    + cfg!(feature = "esp32s31") as u8;

const _: () = assert!(
    SELECTED_CHIPS <= 1,
    "several Espressif chip features are enabled; enable exactly one"
);

#[cfg(all(feature = "dac", not(any(feature = "esp32", feature = "esp32s2"))))]
compile_error!("the DAC adapter supports ESP32 and ESP32-S2");

const _: () = assert!(
    !(cfg!(feature = "usb-serial") && !cfg!(feature = "esp32s3")),
    "the usb-serial feature requires the esp32s3 chip feature"
);

#[cfg(all(feature = "rgb-panel", not(feature = "esp32s3")))]
compile_error!("the rgb-panel feature requires the esp32s3 chip feature");

// The compare-and-set instruction is not supported on PSRAM. Every ESP32 board
// adds PSRAM to the heap, so every build of the chip must disable the
// instruction: `.cargo/config.toml` does. On the ESP32-S3, only the boards
// that add PSRAM to the heap must disable it, and they do so in the board
// build (`tools/dev/build_espressif_image.sh`), which keeps the interrupt
// context of `xtensa-lx-rt` compatible with the precompiled Wi-Fi library
// (platforms#208). Without the flag the compiler emits the instruction
// inline, for PSRAM addresses too, and never calls the functions of the
// module below.
#[cfg(all(feature = "esp32", target_feature = "s32c1i"))]
compile_error!(
    "build ESP32 firmware with `-C target-feature=-s32c1i` (see .cargo/config.toml): \
     the compare-and-set instruction is not supported on PSRAM"
);

#[cfg(any(
    feature = "esp32",
    all(feature = "esp32s3", not(target_feature = "s32c1i")),
))]
pub mod atomics;
#[cfg(any(feature = "esp32", feature = "esp32s3"))]
pub mod backtrace;
pub mod chips;
#[cfg(feature = "console")]
pub mod console;
#[cfg(all(
    feature = "executable-memory",
    any(
        feature = "esp32c5",
        feature = "esp32c6",
        feature = "esp32c61",
        feature = "esp32h2",
        feature = "esp32p4",
        feature = "esp32s2",
        feature = "esp32s3",
    )
))]
pub mod executable_memory;
#[cfg(feature = "executor")]
pub mod executor;
#[cfg(all(feature = "usb-human-interface", feature = "esp32s3"))]
pub mod human_interface;
#[cfg(all(feature = "lcd-i8080", feature = "esp32s3"))]
pub mod lcd;
#[cfg(all(feature = "power-management", feature = "esp32s3"))]
mod light_sleep;
pub mod memory;
#[cfg(feature = "power")]
pub mod power;
#[cfg(feature = "random")]
pub mod random;
#[cfg(feature = "real-time-clock")]
pub mod real_time_clock;
#[cfg(all(feature = "rgb-panel", feature = "esp32s3"))]
pub mod rgb_panel;
#[cfg(feature = "esp32")]
pub mod rom_memory;
#[cfg(all(feature = "sd-card", feature = "esp32s3"))]
pub mod sd_card;
#[cfg(feature = "speaker")]
pub mod speaker;
#[cfg(all(feature = "spi-display", feature = "esp32"))]
pub mod spi_display;
#[cfg(feature = "time")]
pub mod time;

#[cfg(feature = "gpio")]
pub mod shared;

pub mod peripherals;

pub extern crate memory as memory_exported;

#[cfg(feature = "watchdog")]
pub mod watchdog;

#[cfg(all(feature = "usb-serial", feature = "esp32s3"))]
pub mod usb_device;

#[cfg(feature = "wifi")]
pub mod wifi;

#[cfg(all(feature = "crash", any(feature = "esp32", feature = "esp32s3")))]
pub mod crash;
