# 0073. Two 6 MiB firmware slots and an ESP-IDF rollback bootloader on the WT32-SC01 Plus

- Status: Accepted (supersedes the WT32-SC01 Plus layout of 0023 and the WT32-SC01 Plus bootloader of 0039)
- Date: 2026-12-19
- Source: Recorded in [platforms#349](https://github.com/xila-project/platforms/issues/349)
- Crates: `xila-board-wt32-sc01-plus`
- Review trigger: the firmware image with `transport_layer_security` uses more than 90 % of a slot, a signed Secure Boot v2 bootloader does not fit 64 KiB, or a new ESP-IDF release fixes a bootloader defect that affects the board.

## Context

An over-the-air update needs a place for the new firmware image while the
current image runs, and a way back when the new image does not start. Layout
revision 1 of the WT32-SC01 Plus had one 4 MiB factory partition at `0x10000`
and 12,517,376 bytes of storage at `0x410000` (0023). The image with
`transport_layer_security` measured 5,036,152 bytes (platforms#304), so it did
not fit. The espflash 4.7.0 bootloader (0039) reads the partition table at
`0x8000` and has no rollback states.

The maintainer compared two designs on 2026-12-18 (platforms#349): two firmware
slots with the rollback of the ESP-IDF bootloader, or one slot with a copy hook
in the bootloader. The maintainer chose two slots of 6 MiB.

## Decision

Layout revision 2 in [layout.toml](../../examples/boards/wt32-sc01-plus/layout.toml):

| Partition | ESP-IDF type | Offset | Size |
| --- | --- | --- | --- |
| `bootloader` | | `0x0` | 64 KiB |
| `partition-table` | | `0x10000` | 4 KiB |
| `update-state` | `data`, `ota` | `0x11000` | 8 KiB |
| Not allocated, erased | | `0x13000` | 52 KiB |
| `firmware-a` | `app`, `ota_0` | `0x20000` | 6 MiB |
| `firmware-b` | `app`, `ota_1` | `0x620000` | 6 MiB |
| `storage` | `data`, LittleFS | `0xC20000` | 4,063,232 bytes |

The board has no factory partition: the ESP-IDF anti-rollback does not support
one, and a host installation writes `firmware-a` and erases `update-state`.

The partition table moves to `0x10000` now. Secure Boot v2 and flash
encryption make the bootloader larger, and a later move would erase the storage
of every device again. The application reads the table at the same offset:
`tools/dev/build_espressif_image.sh` reads the offset from the layout and sets
`ESP_BOOTLOADER_ESP_IDF_CONFIG_PARTITION_TABLE_OFFSET`.

The second-stage bootloader comes from ESP-IDF v6.1.1 (commit `051e4c4e`) with
the committed configuration in
[`bootloader/sdkconfig.defaults`](../../examples/boards/wt32-sc01-plus/bootloader/sdkconfig.defaults):
`CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE`, the partition table at `0x10000`, a
16 MiB DIO header at 80 MHz, and `CONFIG_APP_REPRODUCIBLE_BUILD`. Hardware
anti-rollback stays off, because it writes eFuses. The committed
`bootloader.bin` is 20,672 bytes. Its SHA-256 is
`feaa377087d8882ef3f98302756f5f0b0a3ee0e293def46e965b7cfb8ef5b504`, and the
manifests pin it as before (0039). `mise run check:wt32-sc01-plus-bootloader`
builds it again with `tools/dev/build_espressif_bootloader.sh` and compares the
bytes. Two builds from two directories on 2026-12-19 gave the same file.

The firmware update manifest (package_manager#115) identifies the layout by the
SHA-256 of the 3,072-byte partition table that nanoflash generates, not by a
revision number. nanoflash refuses unknown fields in `layout.toml`, and the
digest changes with every offset or size without a number to maintain.

## Impact on the design priorities

- Flash memory: each slot holds 6,291,456 bytes. The default image of
  2,822,176 bytes (2026-12-13) uses 44.9 %. The image with TLS uses 80.0 % and
  leaves 1,255,304 bytes. The storage decreases from 12,517,376 to 4,063,232
  bytes. The seeded image of 2026-12-14 used 498 blocks of 4096 bytes. It fits
  the 992 blocks of the new partition. The microSD card (0031) holds large user
  files.
- RAM: none. The ESP-IDF v6.1.1 bootloader keeps the loader region at
  `0x403CB700`, so the memory that esp-bootloader-esp-idf reclaims (0053) does
  not change.
- CPU time: an update writes the inactive slot while Xila runs. A rollback needs
  no copy at boot.
- Security and stability: the bootloader starts the previous slot when a new
  image resets before it is confirmed. Xila has no own bootloader code.
- Maintainability: the bootloader is a pinned ESP-IDF build with a short
  configuration and one script.

## Alternatives that were rejected

- One slot and a copy hook in the bootloader (platforms#349, specification
  section 16): it keeps 8.4 MB more storage, but it needs own bootloader code
  that cannot change over the air and a copy of about 45 seconds at boot.
- Slots of 5.5 MiB: 1,048,576 bytes more storage, but only 12.7 % free for the
  TLS image. The firmware grew by 57 % in two weeks.
- The espflash bootloader: no rollback states and a fixed table offset.
- A bootloader in Rust: rejected by workspace record 0013.
- A `revision` field in `layout.toml`: nanoflash refuses it.

## Consequences

- The move from revision 1 to revision 2 erases the storage partition. No
  compatibility layer exists before the first release.
- A host installation of the application alone works only while the board
  starts `firmware-a`.
- A new ESP-IDF release or a configuration change gives a new `bootloader.bin`
  and new pinned digests. Standard over-the-air updates do not update the
  bootloader.
- Secure Boot v2 (platforms#350) must fit the signed bootloader in 64 KiB.

## References

- [platforms#349](https://github.com/xila-project/platforms/issues/349): over-the-air update, the measurements and the decision.
- [Firmware update specification, section 3.1](https://github.com/xila-project/workspace/blob/cda903b32b6e6d6b98bb1512057d1a711d15ab1a/documentation/specifications/firmware-update.md)
- [package_manager#115](https://github.com/xila-project/package_manager/issues/115): the signed firmware update manifest.
- 0023: Espressif board layouts. 0039: nanoflash board flashing. 0053: reclaimed bootloader RAM.
