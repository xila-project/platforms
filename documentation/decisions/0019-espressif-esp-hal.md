# 0019. Espressif drivers build on esp-hal, not ESP-IDF

- Status: Accepted
- Date: 2026-11-18
- Source: Inferred
- Crates: `xila-drivers-espressif`
- Review trigger: the legacy xtensa-espidf sections in .cargo/config.toml are removed, or a chip needs ESP-IDF

## Context
No recorded decision was found. This record is inferred from the code and the
history; it states the probable reasons, not a recorded decision. The earlier
monorepository drove the ESP32 through ESP-IDF (esp-idf-sys, the
xtensa-esp32-espidf targets). The current Espressif driver does not.

## Decision
The Espressif driver builds on esp-hal 1.2.2 and esp-storage, not on ESP-IDF.
platforms#53 added the esp-hal GPIO backend for the whole ESP32 family. #54 added
the I2C, SPI and UART adapters (both 2026-11-18). `drivers/espressif/Cargo.toml`
pins `esp-hal = "=1.2.2"`. The probable reasons are that esp-hal is pure Rust (no
C build for the firmware). It covers all 11 chips from one crate and matches the
emulator tooling. The old ESP-IDF setup survives only as legacy: the
`xtensa-esp32*-espidf` sections in `.cargo/config.toml` and the `wokwi/` files
that point at xtensa-esp32-espidf builds.

## Impact on the design priorities
Maintainability: one Rust HAL for the family instead of per-chip C builds. RAM,
flash memory: not measured here. Stability: the esp-hal chip features also
enable portable-atomic on the CAS-less chips (0021).

## Alternatives that were rejected
Driving the chips through ESP-IDF (esp-idf-sys). Still visible in the legacy
config sections; the current driver does not use it.

## Consequences
New Espressif drivers use esp-hal APIs; the wokwi files and the espidf config
sections are leftovers to clean up.

## References
- https://github.com/xila-project/platforms/pull/53.
- https://github.com/xila-project/platforms/pull/54.
- `drivers/espressif/Cargo.toml`, `.cargo/config.toml`, `wokwi/`.
