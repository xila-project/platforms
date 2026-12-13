# 0021. portable-atomic on chips without compare-and-swap

- Status: Accepted
- Date: 2026-11-19
- Source: Recorded (https://github.com/xila-project/platforms/pull/110)
- Crates: `xila-drivers-espressif`
- Review trigger: a multi-core chip without compare-and-set appears

## Context
The ESP32-C2, ESP32-C3 and ESP32-S2 have no atomic compare-and-set instruction.
The Espressif driver used to refuse to build `gpio` on them behind a
`target_has_atomic = "ptr"` gate.

## Decision
After Core moved to `portable-atomic` and `portable-atomic-util`, the driver
builds `gpio` on those chips too (platforms#110). esp-hal's chip features enable
`portable-atomic/unsafe-assume-single-core`, and the crate documentation states
that `portable-atomic/critical-section` must not be combined with it. The
`target_has_atomic = "ptr"` gates and the `compile_error!` guard are removed.

## Impact on the design priorities
Maintainability: one code path for the whole ESP32 family instead of per-chip
gates. RAM, flash memory, CPU time: the portable implementation is a critical
section on single-core chips; not measured. Security and stability: same
semantics as the hardware instruction on single-core chips.

## Alternatives that were rejected
Keeping `gpio` unavailable on chips without compare-and-swap. Rejected once
Core provided the portable implementation; the gate only delayed the family
coverage.

## Consequences
The check matrix (`tools/dev/check_espressif.sh`) covers all 11 chips with
`gpio` enabled. The ESP32-C3 board also uses `portable-atomic` for the
Wi-Fi allocator's scope flag. Compile the PSRAM self-test only on targets
with native atomic operations. This test exercises compiler atomics on
the boards that register external PSRAM.
See [platforms#455](https://github.com/xila-project/platforms/issues/455).

## References
- https://github.com/xila-project/platforms/pull/110.
- `drivers/espressif/src/lib.rs`, `tools/dev/check_espressif.sh`.
