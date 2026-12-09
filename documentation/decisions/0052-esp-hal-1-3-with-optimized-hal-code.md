# 0052. Move the Espressif boards to esp-hal 1.3 and build esp-hal at opt-level 2

- Status: Accepted
- Date: 2026-12-12
- Source: Recorded (https://github.com/xila-project/platforms/issues/398, https://github.com/xila-project/platforms/pull/413)
- Crates: `xila-drivers-espressif`, `xila-firmware-espressif`, `xila-board-wt32-sc01`, `xila-board-wt32-sc01-plus`, `xila-board-esp32-s3-qemu`, `xila-board-esp32-c6-qemu`, `xila-board-esp32-p4-function-ev-board`
- Review trigger: esp-hal links at `opt-level` "z" or "s" with flash operations, or a release of esp-hal changes the placement of `.rwtext.checked`

## Context

Decision 0049 pins esp-hal 1.2.3 and takes `xtensa-lx` and `xtensa-lx-rt` from a
git tag, because the crates.io release of `xtensa-lx-rt` 0.23.0 does not reach
`main` with Rust 1.99 and later. esp-hal 1.3.0 accepts `xtensa-lx-rt` 0.24.0,
which has the fix. esp-hal 1.3 also adds `ESP_HAL_CONFIG_PLACE_WIFI_FAST_PATH_IN_FLASH`
(platforms#393). The Wi-Fi driver `esp-radio` 1.0.0-rc.0 and `esp-phy` 0.4.0,
which accept esp-hal 1.3, are on crates.io since 2026-12-10.

esp-hal 1.3 has breaking changes in the DMA, I2C, RMT, USB Serial/JTAG, CPU
control, clock tree and temperature sensor interfaces. It also moves the memory
map of the reclaimed bootloader region to `esp-bootloader-esp-idf`
(`RECLAIMED_MEMORY_SIZE`).

esp-hal 1.3 places the code that runs while the flash cache is off in the
section `.rwtext.checked`. Its linker script rejects a reference from that
section to flash. At `opt-level` "z" the compiler outlines code into functions
that stay in flash, and the link fails with `prohibited cross reference from
'.rwtext.checked'`.

## Decision

Pin `esp-hal = "=1.3.0"`, `esp-radio = "=1.0.0-rc.0"`, `esp-rtos = "=0.5.0"`
and `esp-storage` 0.11 from crates.io. Remove the `[patch.crates-io]` entries
for `xtensa-lx` and `xtensa-lx-rt`. This supersedes decision 0049.

Build the package `esp-hal` at `opt-level = 2` in the `release-embedded` profile.
A Cargo profile cannot set an optimization level for one target, so the override
applies to every board that uses esp-hal. The Nano 33 BLE does not use esp-hal.

Do not enable `ESP_HAL_CONFIG_PLACE_WIFI_FAST_PATH_IN_FLASH` yet. It lowers
Wi-Fi throughput and raises the current in power-save mode. Platforms#393 holds
the measurements and keeps the open question.

The `__atomic_*` functions of the ESP32 are in `.rwtext.checked`, and their
PSRAM path reaches the critical section through function pointers in RAM
(`drivers/espressif/src/atomics.rs`).

## Impact on the design priorities

Measured on 2026-12-12 on the linked firmware of each board, with Rust 1.100.0.
"Before" is Platforms `8c523b9` (esp-hal 1.2.3). "After" is this change. Flash is
the size of the application image. Static RAM is `.data` plus `.bss`. The main
stack is the `.stack` section, which receives the RAM that remains. All values
are bytes.

| Board | Flash before | Flash after | Static RAM before | Static RAM after | Main stack before | Main stack after |
|---|---:|---:|---:|---:|---:|---:|
| WT32-SC01 | 2,825,008 | 2,836,544 | 128,476 | 125,920 | 68,128 | 70,688 |
| WT32-SC01 Plus | 3,479,008 | 3,483,840 | 246,412 | 247,064 | 51,112 | 50,448 |
| ESP32-P4 Function EV Board | 607,696 | 614,208 | 275,780 | 272,524 | 168,776 | 167,956 |
| ESP32-C6 QEMU | 723,312 | 726,848 | 272,704 | 273,176 | 175,952 | 174,940 |
| ESP32-S3 QEMU | 1,940,864 | 1,931,056 | 230,228 | 230,724 | 70,704 | 69,744 |

Every board stays within the budgets of `tools/ci/size_budgets.toml`.

Cost of the `opt-level` override: only the ESP32-C6 links without it. On the
ESP32-C6 QEMU board, the override makes the application image 1,392 bytes
smaller (726,848 against 728,240 bytes). It adds 344 bytes of `.data` and 504
bytes of `.rwtext` (code in internal RAM), so the main stack is 848 bytes
smaller. The WT32-SC01 (ESP32) and the ESP32-P4 board do not link without the
override (checked on 2026-12-11). Pull request 413 recorded the same failure for
the WT32-SC01 Plus and the ESP32-S3 QEMU board on 2026-12-09.

## Alternatives that were rejected

- Keep esp-hal 1.2.3 until a later release. Rejected because `xtensa-lx-rt` 0.23
  needs a git patch, and because the Wi-Fi fast path option (#393) exists only in
  esp-hal 1.3.
- Set the override for the chips that need it with a Cargo configuration for
  each target. Rejected because Cargo profiles are not target specific.

## Consequences

Every board build compiles esp-hal at `opt-level` 2. The review trigger lists
the upstream change that would allow `opt-level` "z" again.

## References

- https://github.com/xila-project/platforms/issues/398.
- https://github.com/xila-project/platforms/pull/413.
- https://github.com/xila-project/platforms/issues/393.
- Decision 0049.
- `Cargo.toml`, `drivers/espressif/src/atomics.rs`.
