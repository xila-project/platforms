# 0023. One shared Espressif firmware crate and one crate per board

- Status: Accepted (WT32-SC01 Plus layout superseded by 0073, HTTPS section superseded by 0079, the `run(Board)` entry point of the WT32-SC01 Plus superseded by 0127)
- Date: 2026-11-22
- Source: Recorded (https://github.com/xila-project/platforms/pull/175)
- Crates: `xila-firmware-espressif, xila-board-esp32-s3-qemu, xila-board-esp32-c3-qemu, xila-board-esp32-c3-devkitm-1, xila-board-esp32-c6-qemu, xila-board-esp32-p4-function-ev-board, xila-board-wt32-sc01, xila-board-wt32-sc01-plus`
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
to the flash of the board. The first layout of the 16 MiB WT32-SC01 Plus had
a 4 MiB application partition and the rest for LittleFS.
[Record 0073](0073-wt32-sc01-plus-two-firmware-slots.md) supersedes it. The first layout of the 4 MiB WT32-SC01 had
2.25 MiB of application and 1.6875 MiB for LittleFS. That layout is superseded:
see [WebAssembly on the classic WT32-SC01](#webassembly-on-the-classic-wt32-sc01).
The image script fails with a clear
message when the firmware does not fit its factory partition. A new hardware
board is a new folder with a `build:` task and exactly one CI entry. Board
builds stay out of the required gate (platforms#171, platforms#175).

## Impact on the design priorities
Maintainability: no chip or board branches in the shared crate; a new board adds
one small folder. Flash memory: the tables now match the real flash sizes. The
16 MiB WT32-SC01 Plus had a 4 MiB factory partition at `0x10000` and a storage
partition of 12,517,376 bytes (0xBF0000) at `0x410000` (platforms#187). The 4 MiB
WT32-SC01 had a factory partition of 2,359,296 bytes (0x240000) at `0x10000` and
a storage partition of 1,769,472 bytes (0x1B0000) at `0x250000` (platforms#194).
This classic layout is superseded: see
[WebAssembly on the classic WT32-SC01](#webassembly-on-the-classic-wt32-sc01).
Measured firmware sizes (`release-embedded`): ESP32-S3 833,856 bytes (53.0% of
its 1,572,864-byte partition, 89% headroom), ESP32-C6 736,560 bytes (46.8%,
114%), ESP32-P4 599,216 bytes (19.1% of 3,145,728 bytes, 425%) (platforms#171);
WT32-SC01 1,553,360 bytes (65.84% of its earlier factory partition)
(platforms#194);
WT32-SC01 Plus 2,418,128 bytes (57.65% of its 4 MiB partition) (platforms#187).
RAM, CPU time: none. Stability: the firmware and the table cannot disagree on
the storage offset.

## ESP32-C3 with 4 MiB flash

Both ESP32-C3 boards reserve 2 MiB for the factory application at
`0x10000` and 1,984 KiB for LittleFS at `0x210000`. This layout leaves
more than 50% headroom over the DevKitM-1 application with Wi-Fi enabled.
The hardware build reserves its ADC for hardware entropy. QEMU uses UART0
and keeps Wi-Fi and the entropy source disabled.
See [platforms#455](https://github.com/xila-project/platforms/issues/455).

## WebAssembly on the classic WT32-SC01

This section supersedes the classic WT32-SC01 layout in the sections above. The
LittleFS start moves from `0x250000` to `0x330000` (platforms#197). The factory
partition has 3,276,800 bytes and LittleFS has 851,968 bytes. The
signed Calculator and Digits bundles contain 278,073 bytes of extracted files,
and the release build verifies that the complete seeded image fits.

On 7 December 2026, the factory partition could not hold both the on-device
package installer and the neural-network loader. The measurements were as
follows.

| Layout and features | Free in the factory partition | LittleFS |
|---|---:|---:|
| `0x330000`, installer off (chosen) | 234,752 bytes | 851,968 bytes |
| `0x330000`, installer on | 40,768 bytes too large | 851,968 bytes |
| `0x330000`, installer on, neural-network loader off | 18,400 bytes | 851,968 bytes |
| `0x340000`, installer on | 24,768 bytes (computed: 64 KiB more) | 786,432 bytes |

Moving the storage start would have kept the installer at the cost of 64 KiB
of user storage. The installer also fit with the neural-network loader off.
That build could not run the Digits model. The installer stayed off because the
board could run the seeded applications from the extracted bundles.
See [#375](https://github.com/xila-project/platforms/issues/375).

The Core and Applications relock and the LVGL changes reduced the firmware
size (platforms#385). On 8 December 2026, the installer and the neural-network
loader fit together in the existing factory partition.

| Features at `0x330000` | Image size | Free in the factory partition |
|---|---:|---:|
| Previous default (installer off) | 2,716,112 bytes | 560,688 bytes |
| Default with `package-installer` | 2,963,536 bytes | 313,264 bytes |

The board enables `package-installer` by default so users can install packages
on the board. The factory partition has room for the installer and the
neural-network loader. Hardware validation is pending.
See [#375](https://github.com/xila-project/platforms/issues/375).

The default build uses 135,212 bytes of static RAM (`.data` and `.bss`).
The linker reserves 61,392 bytes for the main stack. Issue platforms#359 tracks
the constants that esp-hal copies to RAM.

Keep the neural-network loader because Digits uses it for recognition.
Verified HTTPS and crash reports are already off on this profile. Back up
and restore storage data when migrating from an earlier partition table.

## WAMR instruction RAM on the classic WT32-SC01

The classic WT32-SC01 build enables the esp-hal linker hook for the WAMR
bytecode interpreter. The classic ESP32 has a separate instruction RAM region
for this code, so placement reduces flash cache contention without using the
data RAM that the heap needs. The other board builds leave the hook disabled.
Revisit for the ESP32-S3 boards after a measurement of the heap cost and the
gain there, and if the fast interpreter replaces the classic one (it defines a
function with the same name).
See the [WT32-SC01 measurements](../../examples/boards/wt32-sc01/README.md#wamr-interpreter-in-instruction-ram).

## Verified HTTPS on the WT32-SC01 Plus

Superseded by [0079](0079-wt32-sc01-plus-verified-https.md): layout
revision 2 has room for the client, and the board builds it when a
publisher key is set. The text below records the earlier decision.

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
The emulator matrix runs the QEMU board tasks. The physical board builds
run in a separate advisory matrix. Decision 0080 adds one generic hardware
build for each of the ESP32, ESP32-S3, ESP32-C3 and ESP32-C6.

## References
- https://github.com/xila-project/platforms/pull/171.
- https://github.com/xila-project/platforms/pull/175.
- https://github.com/xila-project/platforms/pull/187.
- https://github.com/xila-project/platforms/pull/194.
- https://github.com/xila-project/platforms/issues/173.
- `examples/boards/README.md`, `firmware/espressif/`.
