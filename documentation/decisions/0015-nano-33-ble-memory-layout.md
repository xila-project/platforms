# 0015. Nano 33 BLE flash and RAM layout behind the Arduino bootloader

- Status: Accepted
- Date: 2026-11-11
- Source: Recorded (https://github.com/xila-project/platforms/pull/71)
- Crates: `xila-nano-33-ble-example, xila-drivers-nordic`
- Review trigger: the firmware grows past its flash region (issue #252) or the bootloader layout changes

## Context
The Arduino Nano 33 BLE (nRF52840) has 1 MiB of flash and 256 KiB of RAM. The
Arduino bootloader owns the first 64 KiB of flash and starts the application at
0x10000. The board has no clock that survives a power cycle.

## Decision
The default layout (`examples/nano_33_ble/memory.x`) gives the firmware 448 KiB
at `0x10000..0x80000`. LittleFS gets the last 512 KiB at `0x80000..0x100000`. The
firmware formats the file system when it finds none. The linker refuses a
firmware that would reach the file system. Builds with the `native-dev` or
`native-linked` features use `memory-native.x` instead. That layout gives 576
KiB of firmware (`0x10000..0xA0000`). LittleFS gets 384 KiB
(`0xA0000..0x100000`). The native C SDK grows the firmware past the default slot
(platforms#242). RAM: static data, then the heap, then 32 KiB of stack; the last
256 bytes survive a reset and carry the crash message. Decision 0038 makes this reservation optional: it exists only when the `crash-report` feature is on. The clock starts from the
build date; `SOURCE_DATE_EPOCH` keeps the builds reproducible. Flashing goes
through the Arduino bootloader. It uses Arduino's fork of bossac
(1.9.1-arduino2). The mainline bossac does not know the nRF52840. The 1200 bps
touch enters the bootloader (`flash.sh`). The thumbv7em target builds the
compact SHA-2 variant; the unrolled one costs about 26 KB of flash
(platforms#88).

## Impact on the design priorities
Flash memory: 448 KiB for the firmware and 512 KiB for the file system. The
default Xila hierarchy alone needs 288 KiB of the file system. It has 35
directories, and LittleFS spends two blocks on each. RAM: 256 KiB minus the
256-byte crash record. Stability: the crash record survives the reset and is
printed at the next boot. CPU time: not measured.

## Alternatives that were rejected
A bootloader partition of our own, or an external SD card. Rejected: the
Arduino bootloader is already on the board and stays, and an SD card adds
hardware. A smaller file system is not possible: a flash page is 4 KiB and
LittleFS spends two blocks on every directory.

## Consequences
`build.rs` selects `memory-native.x` whenever `native-dev` or `native-linked`
is on. The file system address therefore changes with the feature. Flashing
keeps the file system, because bossac writes only the pages of the image.

## References
- https://github.com/xila-project/platforms/pull/71.
- https://github.com/xila-project/platforms/pull/242.
- `examples/nano_33_ble/memory.x`, `memory-native.x`, `build.rs`, `flash.sh`,
  `README.md`.
