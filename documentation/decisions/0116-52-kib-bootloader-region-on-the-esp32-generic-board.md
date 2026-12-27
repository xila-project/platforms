# 0116. Give the ESP32 generic board a 52 KiB bootloader region

- Status: Accepted
- Date: 2026-12-27
- Source: Recorded in [platforms#806](https://github.com/xila-project/platforms/issues/806)
- Crates: `xila-board-esp32-generic`
- Review trigger: a Secure Boot v2 bootloader does not fit in 48 KiB without its signature sector, or the board needs more than 4 KiB of boot data outside the present partitions.

## Context

[Decision 0110](0110-64-kib-bootloader-region-on-the-generic-boards.md) moved
the partition table of the three other generic boards to `0x10000`. It left the
ESP32 generic board as it was, because the maintainer had not decided.

The ROM of the ESP32 loads the bootloader from `0x1000`. With the table at
`0x8000`, the bootloader and its signature sector of 4 KiB have 28,672 bytes.
A signed image can thus be at most 24,576 bytes. The bootloader without Secure
Boot is 25,856 bytes, 1,280 bytes too large. The table offset cannot change
after a release without a write over USB.

With Secure Boot v2, the ROM loads at most 48 KiB (49,152 bytes) and the
signature sector: it first reads the image into a buffer of a fixed size
([ESP-IDF, Bootloader Size](https://docs.espressif.com/projects/esp-idf/en/v6.1.1/esp32/api-guides/bootloader.html#bootloader-size)).
The largest useful table offset is thus `0xE000`.

## Decision

The table moves to `0xE000`. The firmware and the storage do not move.

| Partition | Offset before | Size before | Offset | Size |
| --- | --- | --- | --- | --- |
| `bootloader` | `0x1000` | 28 KiB | `0x1000` | 52 KiB |
| `partition-table` | `0x8000` | 4 KiB | `0xE000` | 4 KiB |
| Not allocated | | | `0xF000` | 4 KiB |
| `firmware` | `0x10000` | 2,048 KiB | `0x10000` | 2,048 KiB |
| `storage` | `0x210000` | 1,984 KiB | `0x210000` | 1,984 KiB |

`tools/dev/build_espressif_bootloader.sh` builds `bootloader.bin` from the
ESP-IDF release that `mise.toml` pins. The settings are those of the replaced
bootloader of espflash: DIO flash at 40 MHz, no rollback, and each chip revision
below 4.0. No setting writes an eFuse. Secure Boot and flash encryption stay off.

Secure Boot v2 needs an ESP32 of revision 3.0 or later. This record keeps room
for it, and does not select it.

The `wt32-sc01` board keeps its table at `0x8000`. It has the same limit, but
its chip has revision 1.0, which has no Secure Boot v2
([platforms#350](https://github.com/xila-project/platforms/issues/350)).

## Impact on the design priorities

- Flash memory: none. Each partition of the firmware and the files keeps its size.
- RAM: none. CPU time: none.
- Security: the region holds the largest bootloader that the ROM accepts, so a
  later Secure Boot v2 bootloader does not need a new table offset.
- Maintainability: one more bootloader file from the script and the continuous
  integration job of decision 0110. The bootloader files of the generic boards
  and the WT32-SC01 Plus come from one ESP-IDF release. The table offset differs
  from the other generic boards. The tools read it from `layout.toml`.

## Alternatives that were rejected

- Move the table to `0x10000`, as on the other generic boards. The firmware
  partition then starts at `0x20000` and loses 64 KiB. The 8 KiB from `0xE000` are
  of no use to the bootloader. An update file of one layout does not start on a
  board with the other one.
- Keep the table at `0x8000` and never sign the bootloader. The layout is then
  fixed for all boards with a 4 MiB ESP32, also those with revision 3.0.
- Keep the table at `0x8000` and make the bootloader smaller, for example
  without its log. The remaining room of a few KiB would have to hold the code
  of Secure Boot v2, and each ESP-IDF release could use it up.

## Consequences

- The 4 KiB at `0xF000` can hold one sector of boot data, such as the keys of
  an encrypted partition. The `otadata` of two firmware slots needs 8 KiB. It can
  have any offset, for example the last 8 KiB of the firmware partition. Two slots
  need another table in each case.
- A release update file starts on a board that has the table at `0x8000`, and an
  older update file starts on a board with the new table. The board keeps its
  bootloader and its table.
- `mise run flash:esp32-generic` writes the bootloader, the table and the
  firmware, and keeps the storage.
- No firmware code of this board reads the partition table. Code that reads it
  with `esp-bootloader-esp-idf` uses the offset of the build, so it does not find
  the table of a board with the other offset.
- The emulator test of the generic boards also starts the ESP32 image.
- The layout needs a test on a board before the first release.
  [Generic development boards](../../examples/boards/README.md#test-the-bootloader-layout-on-a-board)
  gives the commands.

## References

- [platforms#806](https://github.com/xila-project/platforms/issues/806) and
  [platforms#350](https://github.com/xila-project/platforms/issues/350).
- [ESP-IDF Secure Boot v2 on the ESP32](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/security/secure-boot-v2.html).
- 0039: nanoflash board flashing. This record replaces its bootloader of the
  ESP32 generic board. 0080: generic images.
- 0110: the other generic boards.
