# 0105. One Nano 33 BLE flash layout with 512 KiB of firmware

- Status: Accepted
- Date: 2026-12-26
- Source: Recorded (https://github.com/xila-project/platforms/issues/793)
- Crates: `xila-nano-33-ble-example`
- Review trigger: the seeded image leaves too little free storage for the user, or a build grows past 512 KiB

## Context

The partition layout cannot change after a release without the loss of the
stored files. [Decision 0015](0015-nano-33-ble-memory-layout.md) gave the
default build 448 KiB of firmware and 512 KiB of LittleFS. The `native-linked`
and `native-dev` features used a second layout with 576 KiB and 384 KiB, so a
change of features moved the file system. The firmware has overflowed 448 KiB
before (platforms#252).

## Decision

Each build uses `examples/nano_33_ble/layout.toml`: 512 KiB of firmware at
`0x10000`-`0x90000` and 448 KiB of LittleFS at `0x90000`-`0x100000`. The
Arduino bootloader keeps the first 64 KiB. `layout-native.toml` is removed.

## Impact on the design priorities

Measured on 2026-12-25 (`main` 40277d4, continuous integration artifacts).

- Flash memory: the firmware image is 373,260 bytes, so 151,028 bytes of the
  partition are free.
- Storage: the seeded image uses 79 blocks of 4 KiB. It leaves 33 blocks
  (132 KiB) free before the first login. The 512 KiB partition left 49 blocks
  (196 KiB).
- RAM: no change.

## Alternatives that were rejected

- Keep 448 KiB and 512 KiB. The user keeps 64 KiB more storage. The firmware
  has 85,492 bytes free, and a later feature can force a layout change after a
  release.
- 576 KiB and 384 KiB. The firmware uses 63% of it, and the user keeps only
  68 KiB of storage.
- Keep two layouts. A change of features moves the file system, and the
  firmware does not migrate the files.

## Consequences

A board with the earlier default layout needs a new storage image. A firmware
update alone does not move the files. A build with `native-linked` or
`native-dev` must fit 512 KiB too.

## References

- https://github.com/xila-project/platforms/issues/793
- Arduino core: `upload.maximum_size=983040` for `nano33ble` in
  [boards.txt](https://github.com/arduino/ArduinoCore-mbed/blob/main/boards.txt).
