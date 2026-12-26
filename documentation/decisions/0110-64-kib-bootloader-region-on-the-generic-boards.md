# 0110. Give the generic ESP32-S3, ESP32-C6 and ESP32-C3 boards a 64 KiB bootloader region

- Status: Accepted
- Date: 2026-12-26
- Source: Recorded in [platforms#350](https://github.com/xila-project/platforms/issues/350)
- Crates: `xila-board-esp32-s3-generic, xila-board-esp32-c6-generic, xila-board-esp32-c3-generic`
- Review trigger: a signed Secure Boot v2 bootloader does not fit in 64 KiB, or the firmware of one of these boards needs more than two thirds of its partition.

## Context

The partition table of the generic boards was at `0x8000`, the default of
ESP-IDF. With Secure Boot v2 the bootloader image and its signature sector of
4 KiB must end before the table, so the image could be at most 28,672 bytes.
The bootloaders without Secure Boot measure 20,560 bytes to 21,504 bytes. The
size with Secure Boot and flash encryption is not measured. ESP-IDF
recommends a table offset above `0x8000` for Secure Boot v2. The table offset
cannot change after a release without a new full installation.

## Decision

The maintainer chose this on 2026-12-26 for the ESP32-S3 and ESP32-C6 generic
boards, before version 0.1. The ESP32-C3 generic board is also a release board,
with the same limit, so it takes the same layout. This is the method of the
WT32-SC01 Plus ([decision 0073](0073-wt32-sc01-plus-two-firmware-slots.md)),
without the second firmware slot and without rollback.

| Partition | Offset | ESP32-S3 | ESP32-C6 | ESP32-C3 |
| --- | --- | --- | --- | --- |
| `bootloader` | `0x0` | 64 KiB | 64 KiB | 64 KiB |
| `partition-table` | `0x10000` | 4 KiB | 4 KiB | 4 KiB |
| `firmware` | `0x20000` | 3,008 KiB | 2,496 KiB | 1,984 KiB |
| `storage` | unchanged | 960 KiB at `0x310000` | 1,472 KiB at `0x290000` | 1,984 KiB at `0x210000` |

The bootloader of espflash reads the table at `0x8000`, so Xila builds these
bootloaders. Each board has `bootloader/sdkconfig.defaults`.
`tools/dev/build_espressif_bootloader.sh` builds it with the ESP-IDF release
that `mise.toml` pins, and the project in `tools/dev/espressif_bootloader`,
which the WT32-SC01 Plus uses too. The settings are those of the replaced
bootloader: DIO flash, the same flash frequency and no rollback. No setting
writes an eFuse. Secure Boot and flash encryption stay off.

A signed bootloader does not fit on the ESP32 generic board. Its bootloader
starts at `0x1000` and its table is at `0x8000`, so a signed image can be at
most 24,576 bytes. The present file without Secure Boot is 25,856 bytes, which
is 1,280 bytes too large. Secure Boot v2 also needs chip revision 3.0.
[platforms#806](https://github.com/xila-project/platforms/issues/806) holds the
options. The maintainer decides before version 0.1.

## Impact on the design priorities

- Flash memory: each firmware partition loses 64 KiB. The storage keeps its
  offset and size. On 2026-12-25, on main at `705ca9fc`, the images used:

  | Board | Image (bytes) | Partition (bytes) | Free (bytes) |
  | --- | ---: | ---: | ---: |
  | ESP32-S3 | 1,796,816 | 3,080,192 (58.3 %) | 1,283,376 |
  | ESP32-C6 | 1,659,984 | 2,555,904 (64.9 %) | 895,920 |
  | ESP32-C3 | 1,228,272 | 2,031,616 (60.5 %) | 803,344 |

- RAM: none. CPU time: none.
- Security: a later Secure Boot v2 bootloader does not need a new table offset.
- Maintainability: three more committed bootloader files, built by one script
  and compared by one continuous integration job.

## Alternatives that were rejected

- Keep the table at `0x8000`. A board that gets Secure Boot later then needs a
  new full installation, or its bootloader must stay below 28,672 bytes.
- The same change on the ESP32 generic board. The maintainer did not decide it
  ([platforms#806](https://github.com/xila-project/platforms/issues/806)).

## Consequences

- A board that has the layout with the table at `0x8000` needs a new full
  installation: the bootloader, the partition table and the firmware. A release
  update file writes only the firmware, so it makes such a board unable to
  start. An older update file does the same to a board with the new layout.
- A flash task of these boards writes the bootloader, the table and the
  firmware, and keeps the storage, which does not move.
- The layout needs a test on a board of each chip before the first release.
  [Generic development boards](../../examples/boards/README.md#test-the-bootloader-layout-on-a-board)
  gives the commands. In the emulator, the continuous integration starts the
  three images. The ESP32-C6 test stops at the first line of the firmware,
  because the emulator reads DIO flash incorrectly on this chip and the storage
  does not mount
  ([platforms#130](https://github.com/xila-project/platforms/issues/130)).

## References

- [platforms#350](https://github.com/xila-project/platforms/issues/350).
- [platforms#806](https://github.com/xila-project/platforms/issues/806): the
  ESP32 generic board.
- [ESP-IDF partition tables](https://docs.espressif.com/projects/esp-idf/en/stable/esp32s3/api-guides/partition-tables.html)
  and [Secure Boot v2](https://docs.espressif.com/projects/esp-idf/en/stable/esp32s3/security/secure-boot-v2.html).
- 0039: nanoflash board flashing. This record replaces its bootloaders of the
  three generic boards.
- 0073: WT32-SC01 Plus layout. 0080: generic images.
