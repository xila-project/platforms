# 0017. One shared Espressif firmware crate and one crate per board

- Status: Accepted
- Date: 2026-11-22
- Source: Recorded (https://github.com/xila-project/platforms/pull/175)
- Crates: `xila-firmware-espressif, xila-board-esp32-s3-qemu, xila-board-esp32-c6-qemu, xila-board-esp32-p4-function-ev-board, xila-board-wt32-sc01, xila-board-wt32-sc01-plus`
- Review trigger: a board needs more than one chip feature or the firmware outgrows its factory partition

## Context
`examples/esp32` used to build every chip and board from one crate, through
mutually exclusive Cargo features and `cfg` branches (issue #173).
`partitions.csv` reserved a 3 MB application partition and 960 KB of LittleFS on
every chip. The 4 MB chips cannot hold that. The 16 MB ESP32-P4 wasted 12 MB
(platforms#171).

## Decision
`firmware/espressif` holds the whole startup: allocator, console, memory report,
subsystems, LittleFS, devices, accounts, executables, sessions and the lifecycle
supervisor. A board calls `initialize_heap()` and then `run(Board)`. `Board`
carries the name, the console port, the flash and its storage partition. It also
carries the random device, the memory report and the sessions to start. Each
board in `examples/boards/<board>` selects exactly one chip feature, sets its
pins and peripherals, and provides its panic handler. Each board keeps its
`partitions.csv` beside it. The shared build script
(`examples/boards/build_support.rs`) passes the LittleFS partition to the
firmware. The variables are `XILA_STORAGE_OFFSET` and `XILA_STORAGE_LENGTH`. The
table and the firmware therefore cannot disagree. The partition tables are sized
to the flash of the board. The 16 MiB WT32-SC01 Plus gets a 4 MiB application
partition and the rest for LittleFS. The 4 MiB WT32-SC01 gets 2.25 MiB of
application and 1.6875 MiB for LittleFS. The image script fails with a clear
message when the firmware does not fit its factory partition. A new hardware
board is a new folder with a `build:` task and exactly one CI entry. Board
builds stay out of the required gate (platforms#171, platforms#175).

## Impact on the design priorities
Maintainability: no chip or board branches in the shared crate; a new board adds
one small folder. Flash memory: the tables now match the real flash sizes.
Measured headroom after platforms#171: 89% on the S3, 114% on the C6 and 425% on
the P4. RAM, CPU time: none. Stability: the firmware and the table cannot
disagree on the storage offset.

## Alternatives that were rejected
One crate with per-chip features. Rejected in issue #173: mutually exclusive
features hide the dependency graph and make every board change touch shared
code.

## Consequences
The emulator matrix runs the two QEMU board tasks; the P4 and the WT32-SC01
Plus are advisory build jobs. No generic "chip only" hardware build remains.

## References
- https://github.com/xila-project/platforms/pull/171.
- https://github.com/xila-project/platforms/pull/175.
- https://github.com/xila-project/platforms/issues/173.
- `examples/boards/README.md`, `firmware/espressif/`.
