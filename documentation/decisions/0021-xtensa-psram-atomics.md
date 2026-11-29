# 0021. No compare-and-set on PSRAM on Xtensa; cache erratum flags on ESP32

- Status: Accepted
- Date: 2026-11-24
- Source: Recorded (https://github.com/xila-project/platforms/pull/203)
- Crates: `xila-drivers-espressif, xila-board-wt32-sc01`
- Review trigger: issues #208 and #209 settle whether S32C1I is safe on PSRAM or a new Xtensa chip appears

## Context
The Xtensa `S32C1I` instruction is the only atomic read-modify-write of the
ESP32, and Espressif does not support it on external RAM (PSRAM): what is not
assured there is atomicity, and a failure would be a silent race with no
exception. Separately, the ESP32 revision v1.x cache erratum (CPU-3.9) can lose
a PSRAM store that a load of the same address follows in the same pipeline
window.

## Decision
For `xtensa-esp32-none-elf`, `.cargo/config.toml` disables the `s32c1i` target
feature (`-C target-feature=-s32c1i`) and adds
`-mfix-esp32-psram-cache-issue -mfix-esp32-psram-cache-strategy=memw`. The
compiler then calls `__atomic_*` functions, and
`drivers/espressif/src/atomics.rs` provides them: internal memory takes the
hardware instruction inside an interrupt-masked pair (the SCOMPARE1 register is
no longer saved by the exception handlers without the feature), PSRAM takes a
plain read and write inside a critical section, and stores to PSRAM take the
critical section too. `tools/dev/build_espressif_image.sh` checks the ELF so
that `S32C1I` appears in one function only
(`xila_esp32_hardware_compare_and_set`). The C code of the board builds gets
the same erratum workaround through `CFLAGS`. LVGL's C code is compiled with
`-mlongcalls`, as ESP-IDF does, because calls to the ROM routines can be out of
range otherwise (issue #247 tracks the removal). See issues #208 and #209 for
the precompiled Wi-Fi libraries on the classic board.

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
- https://github.com/xila-project/platforms/pull/203
- https://github.com/xila-project/platforms/issues/208
- https://github.com/xila-project/platforms/issues/209
- https://github.com/xila-project/platforms/issues/247
- `.cargo/config.toml`, `drivers/espressif/src/atomics.rs`
