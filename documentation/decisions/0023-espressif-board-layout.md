# 0023. One shared Espressif firmware crate and one crate per board

- Status: Accepted
- Date: 2026-11-22
- Source: Recorded (https://github.com/xila-project/platforms/pull/175)
- Crates: `xila-firmware-espressif, xila-board-esp32-s3-qemu, xila-board-esp32-c6-qemu, xila-board-esp32-p4-function-ev-board, xila-board-wt32-sc01, xila-board-wt32-sc01-plus`
- Review trigger: a board needs more than one chip feature or the firmware outgrows its factory partition

## Context
`examples/esp32` used to build every chip and board from one crate, through
mutually exclusive Cargo features and `cfg` branches (issue #173).
The previous partition table reserved a 3 MB application partition and 960 KB of LittleFS on
every chip. The 4 MB chips cannot hold that. The 16 MB ESP32-P4 wasted 12 MB
(platforms#171).

## Decision
`firmware/espressif` holds the whole startup: allocator, console, memory report,
subsystems, LittleFS, devices, accounts, executables, sessions and the lifecycle
supervisor. A board calls `initialize_heap()` and then `run(Board)`. `Board`
carries the name, the console port, the flash and its storage partition. It also
carries the random device, the memory report and the sessions to start. Each
board in `examples/boards/<board>` selects exactly one chip feature, sets its
pins and peripherals, and provides its panic handler. Each physical board keeps its
nanoflash `layout.toml` beside it. The shared build script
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
one small folder. Flash memory: the tables now match the real flash sizes. The
16 MiB WT32-SC01 Plus has a 4 MiB factory partition at `0x10000` and a storage
partition of 12,517,376 bytes (0xBF0000) at `0x410000` (platforms#187). The 4 MiB
WT32-SC01 has a factory partition of 2,359,296 bytes (0x240000) at `0x10000` and
a storage partition of 1,769,472 bytes (0x1B0000) at `0x250000` (platforms#194).
Measured firmware sizes (`release-embedded`): ESP32-S3 833,856 bytes (53.0% of
its 1,572,864-byte partition, 89% headroom), ESP32-C6 736,560 bytes (46.8%,
114%), ESP32-P4 599,216 bytes (19.1% of 3,145,728 bytes, 425%) (platforms#171);
WT32-SC01 1,553,360 bytes (65.84% of its factory partition) (platforms#194);
WT32-SC01 Plus 2,418,128 bytes (57.65% of its 4 MiB partition) (platforms#187).
RAM, CPU time: none. Stability: the firmware and the table cannot disagree on
the storage offset.

## WebAssembly on the classic WT32-SC01

The LittleFS start moves from `0x250000` to `0x330000` (platforms#197). The
factory partition has 3,276,800 bytes and LittleFS has 851,968 bytes. The
signed Calculator and Digits bundles contain 278,073 bytes of extracted files,
and the release build verifies that the complete seeded image fits.

The on-device package installer is behind the `package-installer` feature and
is off on this board. Measured on 7 December 2026:

| Layout and features | Free in the factory partition | LittleFS |
|---|---:|---:|
| `0x330000`, installer off (chosen) | 234,752 bytes | 851,968 bytes |
| `0x330000`, installer on | 40,768 bytes too large | 851,968 bytes |
| `0x330000`, installer on, neural-network loader off | 18,400 bytes | 851,968 bytes |
| `0x340000`, installer on | 24,768 bytes (computed: 64 KiB more) | 786,432 bytes |

Moving the storage start keeps the installer, but leaves about a tenth of the
margin and takes 64 KiB from user files. The installer profile without the
neural-network loader fits, but Digits then cannot run its model
([#375](https://github.com/xila-project/platforms/issues/375)). The seeded applications arrive
extracted, so the board does not need the installer to run them. Revisit this
when the board can download packages, or when the firmware shrinks enough to
carry the installer with a useful margin.

Measured again on 8 December 2026, after the Core and Applications relock
(platforms#381, platforms#362, platforms#366). The partitions did not change:

| Features at `0x330000` | Free in the factory partition |
|---|---:|
| Default (installer off) | 560,688 bytes |
| Default and `package-installer` | 313,264 bytes |

The installer and the neural-network loader now fit together. The reason to
leave the installer off by default no longer comes from the partition size, so
[#375](https://github.com/xila-project/platforms/issues/375) holds the decision
to turn it on. The installer image has not run on a board.

Static RAM (`.data` and `.bss`) is 134,304 bytes and the main stack has 62,304
bytes. platforms#359 tracks the constants that esp-hal copies to RAM.

Keep the neural-network loader because Digits uses it for recognition.
Verified HTTPS and crash reports are already off on this profile. Back up
and restore storage data when migrating from an earlier partition table.

## Verified HTTPS on the WT32-SC01 Plus

Keep the 4 MiB factory partition and the existing LittleFS offset.
The default and USB human interface images fit with TLS disabled. With the
compiler workaround, their TLS variants require 5,007,904 and 5,052,672
application bytes, respectively. Leave the `transport_layer_security`
Cargo feature off by default. When both TLS and `usb-human-interface` are
enabled, reserve 184 KiB for the internal heap to give the main stack at
least 40 KiB. The linker enforces this minimum. The other builds reserve
188 KiB for the internal heap. See [Platforms #186](https://github.com/xila-project/platforms/issues/186).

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
- https://github.com/xila-project/platforms/pull/187.
- https://github.com/xila-project/platforms/pull/194.
- https://github.com/xila-project/platforms/issues/173.
- `examples/boards/README.md`, `firmware/espressif/`.
