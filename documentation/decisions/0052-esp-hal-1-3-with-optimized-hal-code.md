# 0052. Move the Espressif boards to esp-hal 1.3 and build esp-hal at opt-level 2 where it needs it

- Status: Accepted (the `esp-storage` pin is superseded by 0074, the placement of the Wi-Fi code by 0123)
- Date: 2026-12-12
- Source: Recorded (https://github.com/xila-project/platforms/issues/398, https://github.com/xila-project/platforms/pull/413)
- Crates: `xila-drivers-espressif`, `xila-firmware-espressif`, `xila-board-wt32-sc01`, `xila-board-wt32-sc01-plus`, `xila-board-esp32-s3-qemu`, `xila-board-esp32-c3-qemu`, `xila-board-esp32-c3-devkitm-1`, `xila-board-esp32-c6-qemu`, `xila-board-esp32-p4-function-ev-board`
- Review trigger: esp-hal links at `opt-level` "z" or "s" on the ESP32, the ESP32-S3 or the ESP32-P4, a release of esp-hal changes the placement of `.rwtext.checked`, or the firmware moves from esp-storage to `esp_hal::flash`

## Context

Decision 0049 (2026-12-10, [platforms#414](https://github.com/xila-project/platforms/pull/414): with Rust 1.100, Core update and esp-hal 1.2.3, WT32-SC01 was 23,616 B smaller in flash and 6,968 B smaller in static RAM; `.rodata..Lswitch.table.*` fell from 19,755 to 12,734 B) pins esp-hal 1.2.3 and takes `xtensa-lx` and `xtensa-lx-rt` from a
git tag, because the crates.io release of `xtensa-lx-rt` 0.23.0 does not reach
`main` with Rust 1.99 and later. esp-hal 1.3.0 accepts `xtensa-lx-rt` 0.24.0,
which has the fix. esp-hal 1.3 also adds `ESP_HAL_CONFIG_PLACE_WIFI_FAST_PATH_IN_FLASH`
(platforms#393). The Wi-Fi driver `esp-radio` 1.0.0-rc.0 and `esp-phy` 0.4.0,
which accept esp-hal 1.3, are on crates.io since 2026-12-10.

esp-hal 1.3 has breaking changes in the DMA, I2C, RMT, USB Serial/JTAG, CPU
control, clock tree and temperature sensor interfaces. It also moves the memory
map of the reclaimed bootloader region to `esp-bootloader-esp-idf`
(`RECLAIMED_MEMORY_SIZE`).

esp-hal 1.3 places the code that runs while the flash cache is off in the
section `.rwtext.checked`. Its linker script rejects a reference from that
section to flash. At `opt-level` "z" the compiler outlines code into functions
that stay in flash, and the link fails with `prohibited cross reference from
'.rwtext.checked'`.

## Decision

Pin `esp-hal = "=1.3.0"`, `esp-radio = "=1.0.0-rc.0"`, `esp-rtos = "=0.5.0"`
and `esp-storage` 0.11 from crates.io. Remove the `[patch.crates-io]` entries
for `xtensa-lx` and `xtensa-lx-rt`. This supersedes decision 0049.

Build the package `esp-hal` at `opt-level = 2` on the ESP32, the ESP32-S3 and
the ESP32-P4. These chips do not link at "z". The ESP32-C3 and ESP32-C6 link
at "z", so their builds keep "z" for esp-hal. A Cargo profile cannot set an optimization level
for one target. `tools/dev/build_espressif_image.sh` passes
`--config 'profile.release-embedded.package.esp-hal.opt-level=2'` for these
boards (the function `optimize_esp_hal`), and the `release-embedded` profile
in `Cargo.toml` has no override. The Nano 33 BLE does not use esp-hal.

Do not enable `ESP_HAL_CONFIG_PLACE_WIFI_FAST_PATH_IN_FLASH` yet. It lowers
Wi-Fi throughput and raises the current in power-save mode. Platforms#393 holds
the measurements and keeps the open question.

The `__atomic_*` functions of the ESP32 are in `.rwtext.checked`, and their
PSRAM path reaches the critical section through function pointers in RAM
(`drivers/espressif/src/atomics.rs`).

## Impact on the design priorities

Measured from the linked ELF files, with Rust 1.100.0. Flash is
the size of the application image (the size that `espflash save-image` reports
for the ESP32-P4 and the QEMU boards). Static RAM is `.data` plus `.bss`. The
main stack is the `.stack` section, which receives the RAM that remains. All
values are bytes. "Before" is esp-hal 1.2.3 on the base named for each table.
"After" is this change rebased on that base.

The WT32-SC01 boards, measured on 2026-12-13 on Platforms `dc5516c`
(`origin/main` with the relock of Core and Applications, platforms#453):

| Board | Flash before | Flash after | Static RAM before | Static RAM after | Main stack before | Main stack after |
|---|---:|---:|---:|---:|---:|---:|
| WT32-SC01 | 2,808,304 | 2,821,664 | 108,224 | 108,516 | 88,384 | 88,088 |
| WT32-SC01 Plus | 3,478,576 | 3,480,624 | 246,836 | 247,520 | 46,640 | 47,088 |

Symbol sizes show that esp-hal grows by about 13,500 bytes on the WT32-SC01
and by about 15,200 bytes on the Plus: esp-hal is built at opt-level 2 instead
of "z", and it adds the 1.3 code. The other crates shrink in total. On the
Plus, `firmware_espressif` shrinks by about 8,300 bytes, the Wi-Fi code by
about 1,800 bytes and the other crates by about 3,050 bytes, so the image grows
by 2,048 bytes. These per-crate numbers compare the ELFs of `339b8fd` with ELFs
of an earlier `main` whose commit was not recorded, so they are approximate.
On the Plus, code in internal RAM shrinks by 1,132 bytes (`.rwtext.wifi` from
31,980 to 30,296 bytes, `.rwtext` and `.rwtext.checked` +552 bytes) and static
RAM grows by 684 bytes, so the main stack grows by 448 bytes.

The other boards, measured on 2026-12-12 before platforms#442, on Platforms `fa563c8`
(not measured again after the rebase of 2026-12-13):

| Board | Flash before | Flash after | Static RAM before | Static RAM after | Main stack before | Main stack after |
|---|---:|---:|---:|---:|---:|---:|
| ESP32-P4 Function EV Board | 608,144 | 614,160 | 275,780 | 272,516 | 168,776 | 167,964 |
| ESP32-S3 QEMU | 1,948,080 | 1,936,976 | 230,492 | 231,004 | 70,440 | 69,464 |

The ESP32-C6 QEMU image is not measured again on `fa563c8`, because the build
needs `riscv64-unknown-elf-gcc`, which the measuring machine does not have, and
CI builds it. Measured before the rebase, with base `fe5c298`: flash 723,312
before and 728,240 after, static RAM 272,704 before and 272,832 after, main
stack 175,952 before and 175,788 after.

Every board stays within the budgets of `tools/ci/size_budgets.toml`.

Cost of the `opt-level` override on the ESP32-C6, measured on 2026-12-12 on the
ESP32-C6 QEMU board at `8c523b9`: the override makes the application image
1,392 bytes smaller (726,848 against 728,240 bytes). It adds 344 bytes of `.data`
and 504 bytes of `.rwtext` (code in internal RAM), so the main stack is 848 bytes
smaller. RAM is the first design priority, so the ESP32-C6 does not take the
override: it saves 1,392 bytes of flash and costs 848 bytes of RAM. The table
above is the ESP32-C6 build without the override. The ESP32 and the ESP32-P4 do
not link without it (checked on 2026-12-11), and the ESP32-S3 does not
(checked on 2026-12-09).

## ESP32-C3 boards

Measured on 2026-12-13 with Rust 1.100.0 on Platforms after #413. Both boards
link with esp-hal at opt-level "z". The DevKitM-1 also links with Wi-Fi
disabled. All values are bytes. Static RAM is `.data` plus `.bss`, so it
includes the heap reservation `firmware_espressif::HEAP` (256 KiB without
Wi-Fi, 188 KiB with Wi-Fi) and excludes the code that the linker places in
RAM, `.trap` and `.rwtext*`: 3,284 bytes without Wi-Fi and 36,724 bytes with
Wi-Fi. `size_report.py` counts `.rwtext*` as flash and drops `.trap` on the
RISC-V boards; counting them as static RAM is tracked in
[Platforms #472](https://github.com/xila-project/platforms/issues/472).

| Board | Flash | Static RAM | Main stack |
|---|---:|---:|---:|
| ESP32-C3 QEMU | 623,232 | 270,984 | 46,240 |
| ESP32-C3-DevKitM-1 with Wi-Fi | 1,318,864 | 223,816 | 59,968 |
| ESP32-C3-DevKitM-1 without Wi-Fi | 623,952 | 271,000 | 46,224 |

The QEMU board reaches the login prompt from blank and existing storage.
The DevKitM-1 still needs a hardware boot and Wi-Fi connection test.
See [Platforms #455](https://github.com/xila-project/platforms/issues/455).

## What the link check covers

esp-hal 1.3 checks references from `.rwtext.checked` only. The section has 4,660
bytes on the WT32-SC01 and 2,588 bytes on the WT32-SC01 Plus (ELF at `339b8fd`).
It holds the code of esp-hal that parks the second core, the `__atomic_*`
functions, `xila_esp32_hardware_compare_and_set` and, on the ESP32, the
`esp_rom_spiflash_*` wrappers. On the ESP32, GNU ld does not see local symbols,
so a successful link at "z" is no proof that the code in RAM does not reference
flash. On 2026-12-13 a manual reading of the disassembly of this section in the
ELFs of `339b8fd` found no address in the flash data range (on the ESP32-S3, one
constant equals the start of the PSRAM range; it is a value, not a reference).
This reading was not repeatable. Since platforms#439 the build of each Xtensa
board runs `tools/ci/flash_cache_references.py` on this section. It fails on a
reference to flash or to RAM code outside the section, also through a local
symbol. The RISC-V boards link with LLD, which finds each direct reference, so
they do not run the check.

The check also looks for other code that uses the flash with a cache off. Code
outside the section must not refer to the cache guard of esp-hal, or to a function
of the ROM that suspends a cache or uses the flash. A table of function pointers
in another section must not hold its address either. Two functions of esp-hal,
`esp32_init` and `map_psram`, suspend the data cache of the ESP32-S3 at the start
of the board from `.rwtext`. A person read them for esp-hal 1.3.0, and
`flash_cache_references.toml` lists them. An entry is for one version of esp-hal,
so an update needs a new look.

The check does not find an address of flash that the checked code reads from RAM,
an address that code calculates, a cache that code turns off through a register,
as on the ESP32, or a flash command through `esp_rom_opiflash_exec_cmd`. The
disassembler can lose a direct call after a padding byte in C code. In the checked
section, the check decodes a function again from the target of a forward branch, so
it misses such a call only when no forward branch goes to the code after the byte.
The check does not look for a direct call in code without a function symbol, which
can occur in assembly. It reads only the literal words of such code.

When this decision was made, the flash write path was in esp-storage, which was
in `.rwtext` without a check. Decision 0074 replaced esp-storage with
`esp_hal::flash`, whose code is in `.rwtext.checked` (platforms#438).

## Alternatives that were rejected

- Keep esp-hal 1.2.3 until a later release. Rejected because `xtensa-lx-rt` 0.23
  needs a git patch, and because the Wi-Fi fast path option (#393) exists only in
  esp-hal 1.3.
- Set the override in the `release-embedded` profile of `Cargo.toml` for every
  board. Rejected because the ESP32-C6 does not need it and RAM is the first
  design priority (848 bytes of RAM for 1,392 bytes of flash).
- Set the override with a Cargo configuration for each target. Rejected because
  Cargo profiles and the configuration files are not target specific for
  profile settings. The build script passes `--config` per board instead.

## Consequences

The ESP32, ESP32-S3 and ESP32-P4 builds compile esp-hal at `opt-level` 2. A build
that bypasses `build_espressif_image.sh` does not get the override and fails to
link on these chips. The review trigger lists the upstream change that would
allow `opt-level` "z" again.

## References

- https://github.com/xila-project/platforms/issues/398.
- https://github.com/xila-project/platforms/pull/413.
- https://github.com/xila-project/platforms/issues/393.
- Decision 0049.
- https://github.com/xila-project/platforms/issues/438.
- https://github.com/xila-project/platforms/issues/439.
- `tools/dev/build_espressif_image.sh`, `drivers/espressif/src/atomics.rs`.
