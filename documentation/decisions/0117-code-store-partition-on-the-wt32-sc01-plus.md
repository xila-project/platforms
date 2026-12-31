# 0117. A code store partition on the WT32-SC01 Plus

- Status: Accepted (supersedes the partition table of 0073)
- Date: 2026-12-28
- Source: Recorded in [platforms#781](https://github.com/xila-project/platforms/issues/781)
- Crates: `xila-board-wt32-sc01-plus`
- Review trigger: a firmware image of a release uses more than 85 % of a slot, the code store needs more than 1 MiB, or a signed Secure Boot v2 bootloader does not fit in 64 KiB.

## Context

The code store of Core keeps native programs in flash and runs them from there
(Core decisions 0400 and 0401). It needs a partition of its own. The partition
table of the board has no such partition, and its only free range is 44 KiB.

A partition table is hard to change after the first release:

- An over-the-air update writes a firmware slot, not the table.
- The update manifest names the table by its SHA-256
  ([decision 0073](0073-wt32-sc01-plus-two-firmware-slots.md)). A board with
  another table refuses the update.
- A storage partition with another offset or size loses its files.

## Decision

Layout revision 3 in
[layout.toml](../../examples/boards/wt32-sc01-plus/layout.toml):

| Partition | ESP-IDF type | Offset | Size | Change |
| --- | --- | --- | --- | --- |
| `bootloader` | | `0x0` | 64 KiB | None |
| `partition-table` | | `0x10000` | 4 KiB | None |
| `update-state` | `data`, `ota` | `0x11000` | 8 KiB | None |
| `update-floors` | `0x40`, `0x00` | `0x13000` | 8 KiB | None |
| Not allocated | | `0x15000` | 44 KiB | None |
| `firmware-a` | `app`, `ota_0` | `0x20000` | 5.5 MiB | 512 KiB less |
| `firmware-b` | `app`, `ota_1` | `0x5A0000` | 5.5 MiB | Moved, 512 KiB less |
| `code-store` | `0x40`, `0x01` | `0xB20000` | 1 MiB | New |
| `storage` | `data`, LittleFS | `0xC20000` | 4,063,232 bytes | None |

The two slots give the space, not the storage. The files of a board thus stay.
The flash cache maps pages of 64 KiB, so the partition starts at a multiple of
64 KiB. 1 MiB is 16 of these pages.

No firmware uses the partition now. The code store of this board is separate
work. The type `0x40` is the first one that ESP-IDF leaves to applications, and
the bootloader ignores the partition.

The SHA-256 of the 3,072-byte table changes from
`f94c1b07f70ca067fb498298c05bd118d1b2e4b3d4de1ccff9690266bb3bf244` to
`e5cce13cacf3cbf5adbd58305a6194f54311a2aa9a7f512057eb69c1608d8ec6`.

`flash:wt32-sc01-plus` stopped when the table of the board was different. It now
compares the entry of the storage partition in the two tables: type, offset,
size, label and flags. If the entries are equal, the task replaces the table and
keeps the files.

## Impact on the design priorities

- Flash memory: a slot holds 5,767,168 bytes. Two release images were measured on
  2026-12-28, on fe8bbdd1. The image without the verified HTTPS client has
  2,699,360 bytes (46.8 %). The image with the client has 3,599,744 bytes (62.4 %).
  A Secure Boot v2 image takes whole pages of 64 KiB and a signature sector of
  4 KiB, so a signed image can be at most 5,701,632 bytes.
- RAM: none. CPU time: none.
- Security: the bootloader region stays 64 KiB, for an image of at most 60 KiB
  and its signature sector. The bootloader without Secure Boot has 22,112 bytes.
- Maintainability: no new code on the device. The bootloader file does not
  change, because the bootloader reads the table when it starts.

Decision 0073 rejected slots of 5.5 MiB, because the image with TLS had
5,036,152 bytes. That image had the Wasmi engine. The board uses WAMR now
(applications decision 0047), and its image with TLS is 1.4 MB smaller.

## Alternatives that were rejected

- Take 1 MiB from the end of `storage`. The slots stay 6 MiB, but the file
  system does not mount with another size, so each board loses its files. The
  storage decreases to 3,014,656 bytes.
- Give the store 512 KiB and each slot 5.75 MiB. The programs that are linked in
  the firmware take 347,296 bytes (core#689). An update keeps the old programs
  until the new system is confirmed, so the store needs space for two copies.
- Put the store in the free 44 KiB. It is less than one page of the flash cache.
- Add the partition when the code store arrives. Each board that has the first
  release then needs a write over USB.

## Consequences

Note of 2026-12-31: storage format 2 (Core decision 0470) came after this decision. A
board with revision 2 now needs a new storage image, in each of the ways below. It loses
its accounts, settings and installed packages.

- A board with revision 2 needs `mise run flash:wt32-sc01-plus` once, over USB.
  It keeps its files. It refuses each over-the-air update for revision 3 before
  that, and a board with revision 3 refuses the updates for revision 2.
- The board page refuses to update a board with revision 2 and offers only the
  installation, which deletes the files. The owner who wants to keep the files has
  two ways: `mise run flash:wt32-sc01-plus`, which writes the new table and needs a
  checkout of the source, or `wt32-sc01-plus-update.json`, which keeps the old
  table. The board guide says this before the installation.
- A board with revision 1 loses its files, as with decision 0073.
- A release update file writes the firmware at the same offset as before. A
  board with revision 2 starts with it, but keeps its old table. The board then
  works as before, without a `code-store` partition. It still refuses the
  over-the-air updates for revision 3.
- The new `code-store` range can hold old bytes: the end of the slot `firmware-b`
  of revision 2, or user files of a board that had revision 1, whose storage was
  at `0x410000` to the end of the flash. The code store must not trust these
  bytes. It must accept or erase them at its first start.
- The migration was tested on a board on 2026-12-30, from the release of 28
  December 2026 to f8cd411f with `mise run flash:wt32-sc01-plus`. All 164 files
  and directories were equal before and after, the account signed in, and the
  table had the new digest. The released update file then replaced the firmware
  and kept the files.
- The other way, only the released update file on a board with revision 2, was
  tested on the same day. The files stayed equal, the account signed in, and the
  board kept its old table.

## References

- [platforms#781](https://github.com/xila-project/platforms/issues/781),
  [platforms#349](https://github.com/xila-project/platforms/issues/349) and
  [core#1221](https://github.com/xila-project/core/issues/1221).
- 0023: Espressif board layouts. 0055: storage that does not mount. 0073: two
  firmware slots. 0096: the code store of the STM32F746G-DISCO.
