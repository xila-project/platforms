# 0019. Espressif drivers build on esp-hal, not ESP-IDF

- Status: Accepted
- Date: 2026-11-18
- Source: Recorded (https://github.com/xila-project/platforms/pull/53, https://github.com/xila-project/platforms/pull/54)
- Crates: `xila-drivers-espressif`
- Review trigger: the legacy xtensa-espidf sections in .cargo/config.toml are removed, or a chip needs ESP-IDF

## Context
The earlier monorepository drove the ESP32 through ESP-IDF (esp-idf-sys and the
xtensa-esp32-espidf targets, with the ESP-IDF C toolchain on the build host;
core commit 6c4d64abb5). The maintainer decided to build the new Espressif
drivers on esp-hal instead (platforms#53, platforms#54).

## Decision
The Espressif driver builds on esp-hal 1.2.2 and esp-storage, not on ESP-IDF.
platforms#53 added the esp-hal GPIO backend for the whole ESP32 family, with one
Cargo feature per chip. platforms#54 added the I2C, SPI and UART adapters. Both
merged on 2026-11-18. `drivers/espressif/Cargo.toml` pins `esp-hal = "=1.2.2"`.
The recorded reasons are three. esp-hal is pure Rust, so the firmware needs no
C build and no ESP-IDF toolchain; at run time Xila is pure Rust. One crate
covers all 11 supported chips instead of per-chip C builds. It also matches the
emulator tooling: the pinned Espressif QEMU fork boots this esp-hal and
esp-storage image directly (0020, platforms#129). ESP-IDF survives only outside
the firmware: espflash ships the prebuilt second-stage bootloader compiled from
ESP-IDF's bootloader sources and running before Xila, the partition table keeps
ESP-IDF's CSV file format, and the `esp-bootloader-esp-idf` crate only provides
the `esp_app_desc!()` header that the bootloader expects. The old ESP-IDF setup
also survives as legacy in this repository: the `xtensa-esp32*-espidf` sections
in `.cargo/config.toml` and the `wokwi/` files that point at
xtensa-esp32-espidf builds.

Update 2026-12-10: the pin is `esp-hal = "=1.2.3"`. With the Xtensa 1.100
compiler, esp-hal 1.2.2 puts the literals of `__pre_init` in the wrong section
on the ESP32-S3, and the link fails. The patch release 1.2.3 fixes this.

The same compiler does not keep the order of `global_asm!` blocks. The `Reset`
handler of xtensa-lx-rt 0.23.0 then does not reach `main`, and every Xtensa
firmware faults at boot, although it links. `[patch.crates-io]` pins the
upstream fix (esp-rs/esp-hal#6497), which keeps version 0.23.0. The first
release with the fix, 0.24.0, needs esp-hal 1.3. Remove the pin with that
upgrade (platforms#398). A successful build does not prove that Xtensa firmware
starts: boot it after each toolchain change.

## Impact on the design priorities
Maintainability: one Rust HAL for the family instead of per-chip C builds. RAM,
flash memory: not measured here. Stability: the esp-hal chip features also
enable portable-atomic on the CAS-less chips (0021).

## Alternatives that were rejected
Driving the chips through ESP-IDF (esp-idf-sys), as the earlier monorepository
did. Rejected because it compiles C code into the firmware and needs the ESP-IDF
C toolchain on every build host. It is still visible in the legacy config
sections, but the current driver does not use it.

## Consequences
New Espressif drivers use esp-hal APIs; the wokwi files and the espidf config
sections are leftovers to clean up.

## References
- https://github.com/xila-project/platforms/pull/53.
- https://github.com/xila-project/platforms/pull/54.
- https://github.com/xila-project/platforms/pull/129.
- https://github.com/xila-project/core/commit/6c4d64abb5.
- `drivers/espressif/Cargo.toml`, `.cargo/config.toml`, `wokwi/`.
