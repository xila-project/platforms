# 0010. Nano 33 BLE flash and RAM layout behind the Arduino bootloader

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
at `0x10000..0x80000` and LittleFS the last 512 KiB at `0x80000..0x100000`; the
firmware formats the file system when it finds none, and the linker refuses a
firmware that would reach the file system. Builds with the `native-dev` or
`native-linked` features use `memory-native.x` instead: 576 KiB of firmware
(`0x10000..0xA0000`) and 384 KiB of LittleFS (`0xA0000..0x100000`), because the
native C SDK grows the firmware past the default slot (platforms#242). RAM:
static data, then the heap, then 32 KiB of stack; the last 256 bytes survive a
reset and carry the crash message. The clock starts from the build date;
`SOURCE_DATE_EPOCH` keeps the builds reproducible. Flashing goes through the
Arduino bootloader with Arduino's fork of bossac (1.9.1-arduino2; the mainline
one does not know the nRF52840) after the 1200 bps touch (`flash.sh`). The
thumbv7em target builds the compact SHA-2 variant, because the unrolled one
costs about 26 KB of flash.

## Impact on the design priorities
Flash memory: 448 KiB for the firmware, 512 KiB for the file system; the default
Xila hierarchy alone needs 288 KiB of the file system (35 directories, two
LittleFS blocks each). RAM: 256 KiB minus the 256-byte crash record.
Stability: the crash record survives the reset and is printed at the next boot.
CPU time: not measured.

## Alternatives that were rejected
A bootloader partition of our own, or an external SD card. Rejected: the
Arduino bootloader is already on the board and stays, and an SD card adds
hardware. A smaller file system is not possible: a flash page is 4 KiB and
LittleFS spends two blocks on every directory.

## Consequences
`build.rs` selects `memory-native.x` whenever `native-dev` or `native-linked`
is on, so the file system address changes with the feature; flashing keeps the
file system because bossac writes only the pages of the image.

## References
- https://github.com/xila-project/platforms/pull/71
- https://github.com/xila-project/platforms/pull/242
- `examples/nano_33_ble/memory.x`, `memory-native.x`, `build.rs`, `flash.sh`,
  `README.md`
