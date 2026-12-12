# 0029. No compare-and-set on PSRAM on Xtensa; cache erratum flags on ESP32

- Status: Accepted
- Date: 2026-11-24
- Source: Recorded (https://github.com/xila-project/platforms/pull/203)
- Crates: `xila-drivers-espressif, xila-board-wt32-sc01, xila-board-wt32-sc01-plus`
- Review trigger: issues #208 and #209 settle whether S32C1I is safe on PSRAM or a new Xtensa chip appears

## Context
The Xtensa `S32C1I` instruction is the only atomic read-modify-write of the
ESP32 and the ESP32-S3. Espressif does not support it on external RAM
(PSRAM). What is not assured there is atomicity. A failure would be a silent
race with no exception. Separately, the ESP32 revision v1.x cache erratum
(CPU-3.9) can lose a PSRAM store. A load of the same address can follow in
the same pipeline window.

## Decision
For `xtensa-esp32-none-elf`, `.cargo/config.toml` disables the `s32c1i` target
feature (`-C target-feature=-s32c1i`) and adds
`-mfix-esp32-psram-cache-issue -mfix-esp32-psram-cache-strategy=memw`. The
compiler then calls the `__atomic_*` functions.
`drivers/espressif/src/atomics.rs` provides them. Internal memory takes the
hardware instruction. The function masks interrupts around the comparison.
PSRAM takes a plain read and write inside a critical section. Stores to PSRAM
take the critical section too. `tools/dev/build_espressif_image.sh` checks the
ELF for unexpected uses of S32C1I. The C code of the board builds gets the
same erratum workaround through `CFLAGS`. LVGL's C code is compiled with
`-mlongcalls`, as ESP-IDF does. Calls to the ROM routines can be out of range
otherwise. Issue #247 tracks the removal. See issues #208 and #209 for the
precompiled Wi-Fi libraries.

## The ESP32-S3 boards

The WT32-SC01 Plus adds its 2 MiB of PSRAM to the heap and always links the
precompiled Wi-Fi libraries. Its build applies `-s32c1i` in the Cargo profile,
as the Wi-Fi build of the classic board does, and exempts `xtensa-lx-rt` from
the profile flags: the runtime then builds with the instruction set enabled
and its interrupt context saves and restores SCOMPARE1. The `eloop` functions
of `libwpa_supplicant.a` are the same five as the classic board's; the check
admits them with the reason recorded in the script. The board build refuses,
through a compile error in the board crate, a build that leaves the feature
enabled, so a manual `cargo build` cannot put the instruction back on PSRAM.
The C code of the board gets `-mdisable-hardware-atomics`, so its atomic
operations, if it ever has any, take the same route.

Unlike the Wi-Fi build of the classic board, the build keeps link-time
optimization. The check runs on every build of this board and verifies the
SCOMPARE1 saves in the final ELF; the assembler of the pinned toolchain
accepts the SCOMPARE1 accesses of the runtime with the feature disabled.
Disabling the optimization costs 356 KiB of flash on this board.

The ESP32-S3 QEMU board has no PSRAM. Its build keeps the feature enabled, so
the compiler emits the instruction inline and the atomics module is not
compiled: no build of that board changes, and no dead atomic functions stay
in its image.

## The external memory window of the ESP32-S3

The data cache of the ESP32-S3 maps flash data and PSRAM into one 32 MiB
window, `SOC_EXTRAM_DATA_LOW` to `SOC_EXTRAM_DATA_HIGH` in ESP-IDF
(0x3C000000 to 0x3E000000), the origin that esp-hal names
`psram.extmem_origin`. esp-hal maps PSRAM behind the mapped flash data, at
the first free 64 KiB page boundary, so where PSRAM sits depends on the size
of the flash data. The dispatch of `drivers/espressif::atomics` therefore
treats the whole window as external, as ESP-IDF's
`STDATOMIC_S32C1I_SPIRAM_WORKAROUND` does. Read-only flash data inside the
window can take the critical-section path: no atomic value lives in
read-only memory.

## Precompiled Wi-Fi code

The Wi-Fi library uses S32C1I on static data and on allocations from its own
hooks (platforms#208). The hooks request internal memory only, and the PSRAM
region of the ESP32-S3 offers `DirectMemoryAccess` but not
`AlwaysAccessible`, so radio data cannot land in PSRAM. The five `eloop`
functions of the S3 library are the same as the classic board's. Their
sequences cannot touch PSRAM. The interrupt context must still preserve
SCOMPARE1, so an interrupt cannot change the comparison register between the
two instructions of a sequence.

## Precompiled native SDK code

The C library of the native SDK has the same class of sequences in four
stdio functions (`getc_unlocked`, `getwc_unlocked`, `ungetc_unlocked`,
`ungetwc_unlocked`), which lock the `FILE` that the caller passes. A `FILE`
from `fopen` can reach PSRAM through the native heap (core#1217), so these
sequences can touch PSRAM, unlike the Wi-Fi ones. No release firmware of the
ESP32-S3 links the SDK, and the programs linked in the developer build use
the static standard streams in internal memory, so the check admits the four
functions, with the reason recorded, until the SDK takes software atomics.

## Impact on the design priorities
Security and stability: no silent race on PSRAM; the erratum workaround removes
the lost-write window. CPU time: a critical section instead of one instruction
on PSRAM; not measured. Flash memory: the measured application image of the
WT32-SC01 Plus grows by 5,504 bytes and its static RAM shrinks by 8 bytes
(Platforms d983b89, platforms#209); the ESP32-S3 QEMU image does not change.
The atomics live in RAM, as ESP-IDF's do.

## Alternatives that were rejected
Trusting single uncontended instructions on PSRAM (the boot self-test passes
them) and a PSRAM-only lock allocator. Rejected: a corrupted reference count or
lock on PSRAM would be silent. Setting `-s32c1i` for the whole
`xtensa-esp32s3-none-elf` target in `.cargo/config.toml`. Rejected: both
ESP32-S3 boards link the Wi-Fi libraries, and the flag would remove the
SCOMPARE1 saves from the interrupt context of any build that does not exempt
`xtensa-lx-rt`; the QEMU board would also carry the atomic functions without
external RAM. Disabling link-time optimization on the WT32-SC01 Plus, as the
Wi-Fi build of the classic board does. Rejected: the check verifies the
SCOMPARE1 saves on every build, and the optimization saves 356 KiB of flash.

## Consequences
Every atomic operation checks its address. Both Xtensa boards that add PSRAM
to the heap route their atomic operations through the dispatch; the boot
self-test of the WT32-SC01 Plus now exercises the software path. The boot
self-test, the frame rate and the boot time on the board itself remain for
the maintainer to check.

## References
- https://github.com/xila-project/platforms/pull/203.
- https://github.com/xila-project/platforms/issues/208.
- https://github.com/xila-project/platforms/issues/209.
- https://github.com/xila-project/platforms/issues/247.
- https://github.com/xila-project/core/issues/1217.
- `.cargo/config.toml`, `drivers/espressif/src/atomics.rs`,
  `tools/dev/build_espressif_image.sh`.
