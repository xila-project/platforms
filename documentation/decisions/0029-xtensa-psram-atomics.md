# 0029. No compare-and-set on PSRAM on Xtensa; cache erratum flags on ESP32

- Status: Accepted
- Date: 2026-11-24
- Source: Recorded (https://github.com/xila-project/platforms/pull/203)
- Crates: `xila-drivers-espressif, xila-board-wt32-sc01`
- Review trigger: issues #208 and #209 settle whether S32C1I is safe on PSRAM or a new Xtensa chip appears

## Context
The Xtensa `S32C1I` instruction is the only atomic read-modify-write of the
ESP32. Espressif does not support it on external RAM (PSRAM). What is not
assured there is atomicity. A failure would be a silent race with no exception.
Separately, the ESP32 revision v1.x cache erratum (CPU-3.9) can lose a PSRAM
store. A load of the same address can follow in the same pipeline window.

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
precompiled Wi-Fi libraries on the classic board.

## Precompiled Wi-Fi code on the classic WT32-SC01

The Wi-Fi library uses S32C1I on static data and on its own allocations
(platforms#208). Its allocation hooks require internal memory. The Wi-Fi
build sets `-s32c1i` in the Cargo profile and exempts only `xtensa-lx-rt`.
This lets the runtime save and restore SCOMPARE1 across interrupts. The
compiler still routes the firmware's atomic operations through the address
check. The Wi-Fi build disables link-time optimization so the compiler
assembles the runtime with its own instruction set. The ELF check admits
only the known Wi-Fi functions and requires the interrupt context to
preserve SCOMPARE1 when any of those functions is present. Both C and Rust
keep the PSRAM cache workaround.

## Impact on the design priorities
Security and stability: no silent race on PSRAM; the erratum workaround removes
the lost-write window. CPU time: a critical section instead of one instruction
on PSRAM; not measured. Flash memory: the atomics live in RAM, as ESP-IDF's do.
RAM: not measured.

## Alternatives that were rejected
Trusting single uncontended instructions on PSRAM (the boot self-test passes
them) and a PSRAM-only lock allocator. Rejected: a corrupted reference count or
lock on PSRAM would be silent.

## Consequences
Every atomic operation checks its address; the ESP32-S3 boards share the PSRAM
self-test at boot, and issue #209 tracks extending the same routing to them.

## References
- https://github.com/xila-project/platforms/pull/203.
- https://github.com/xila-project/platforms/issues/208.
- https://github.com/xila-project/platforms/issues/209.
- https://github.com/xila-project/platforms/issues/247.
- `.cargo/config.toml`, `drivers/espressif/src/atomics.rs`.
