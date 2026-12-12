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
The Espressif driver builds on esp-hal and esp-storage, not on ESP-IDF. The
version at the time of this decision was esp-hal 1.2.2. Decision 0052 moves it to
esp-hal 1.3.0.
platforms#53 added the esp-hal GPIO backend for the whole ESP32 family, with one
Cargo feature per chip. platforms#54 added the I2C, SPI and UART adapters. Both
merged on 2026-11-18. `drivers/espressif/Cargo.toml` pinned `esp-hal = "=1.2.2"` on that date.
It pins `esp-hal = "=1.3.0"` since decision 0052.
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
