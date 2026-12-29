# 0118. Identify the board and its flash layout

- Status: Accepted
- Date: 2026-12-28
- Source: Recorded ([Core #1671](https://github.com/xila-project/core/issues/1671))
- Crates: the board crates of `examples/`
- Review trigger: a layout can have the same partitions and need another firmware, or a host needs the layout digest of a board that has no nanoflash layout.

## Context

A host asks a board for its identity with `Describe`, a message of version 5 of
the console protocol
([Core decision 0469](https://github.com/xila-project/core/blob/main/documentation/decisions/0469-identify-a-board-and-sign-in-with-frames.md)).
The responder reads `XILA_BOARD` and `XILA_FLASH_LAYOUT` at build time. The host
does not get a value that the build did not set. No build of this repository set
them.

Core gives the form of the layout value: the name of the algorithm, a colon and
the digest. It does not say which bytes have this digest.

## Decision

`tools/dev/board_identity.py` makes the two values from files that each board
already has. Each firmware build evaluates its output.

- **Board.** The name of the board directory, with hyphens. The release files
  and `size_budgets.toml` use the same name. The manifest of the Nano 33 BLE has
  another identifier, `arduino-nano-33-ble`, which nanoflash shows to a person.
- **Flash layout with a partition table.** The SHA-256 of the 3,072-byte
  partition table that nanoflash generates from `layout.toml`. A firmware update
  manifest names the layout with the same digest
  ([decision 0073](0073-wt32-sc01-plus-two-firmware-slots.md)).
- **Flash layout without such a table.** The SHA-256 of one line for each
  partition: name, offset and size, for example `firmware 0x10000 0x80000`, and a
  line feed. This applies to the Arm boards, which have no table in the flash,
  and to the boards with a `partitions.csv` (ESP32-P4 and QEMU).

A change of a partition changes the value without another step. A change of a
comment does not. A test calculates the values of all boards, and fails for a
board or a firmware build without them.

## Impact on the design priorities

- RAM: none. The responder already has the table of the values.
- Flash memory: the two texts, only with `console_management`. `.rodata` grows by
  88 bytes on the WT32-SC01 Plus and by 80 bytes on the WT32-SC01, and both images
  keep their size (measured on 2026-12-28).
- CPU time: none.
- Security and stability: a host can refuse a firmware for another board before
  it writes. The layout value is not sufficient to refuse a firmware for another
  layout (see "Consequences"). The values are not a secret. A board gives them
  before the sign-in only with the sign-in frames of
  [Applications #866](https://github.com/xila-project/applications/pull/866).
- Maintainability: one script, and two lines in each build that does not use
  `build_espressif_image.sh`.

## Alternatives that were rejected

- The digest of `layout.toml`. A new comment changes it, and it is not the
  digest of the update manifest.
- The digest of the generated constants of nanoflash for the Arm boards. A new
  version of nanoflash can change this text without a change of the layout.
- A build script of the board crate. Cargo builds the responder before the board
  crate, and a build script cannot give a variable to a dependency.
- The values by hand in each task. A changed layout would keep the old value.

## Consequences

- The layout value belongs to the firmware: it is the layout for which the
  firmware was built. It can differ from the partition table in the flash,
  because a release update file keeps the old table. A WT32-SC01 Plus with the
  table of layout revision 2 and a firmware for revision 3 gives the value of
  revision 3. An ESP32 generic board with the table at `0x8000` has the same case
  ([decision 0116](0116-52-kib-bootloader-region-on-the-esp32-generic-board.md)).
  A host must read the partition table from the flash before it writes.
- A direct `cargo build` of a board has no identity, unless the caller sets the
  two variables. The mise tasks set them.
- A value of the caller has no effect in the mise tasks.
- The value of a board changes when it moves from `partitions.csv` to
  `layout.toml`.
