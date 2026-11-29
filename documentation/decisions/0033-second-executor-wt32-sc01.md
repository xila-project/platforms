# 0033. An opt-in second executor on the dual-core WT32-SC01

- Status: Accepted
- Date: 2026-11-27
- Source: Recorded (https://github.com/xila-project/platforms/pull/246)
- Crates: `xila-firmware-espressif, xila-board-wt32-sc01`
- Review trigger: executables move to core 1, or the PSRAM atomic workaround of record 0029 changes (issues #208, #209)

## Context
The WT32-SC01 has an ESP32-S3 with two Xtensa cores. The default build runs
everything on core 0 and leaves core 1 idle.

## Decision
The `dual-core` Cargo feature on `xila-firmware-espressif` adds a second
executor. It uses a 24 KiB internal stack and its own ready queue. Software
interrupts wake the destination core. The display, LVGL and executable tasks
stay on core 0. The firmware uses the shared-cache PSRAM mapping. It parks
the other core during flash writes and erases. The write path must not
allocate while the other core is parked, because it may hold the heap lock.
Boot self-checks are bounded by a poll count and panic loudly on failure.

## Impact on the design priorities
CPU time: the second core takes background work off core 0. RAM: 24 KiB of
internal SRAM for the second stack. Stability: the parked-core rule keeps
flash writes safe. The executor symbols, wake flags and task slots sit in
internal RAM. Security: the PSRAM compare-and-set workaround of record 0029
still applies. Not measured on hardware yet.

## Alternatives that were rejected
A dual-core build on the WT32-SC01 Plus. Rejected for now: with the PSRAM
atomic workaround, the Wi-Fi library needs an exception frame that the
optimization builds could not assemble. The dual-core image also exceeded the
4 MiB factory partition (issues #208, #209).

## Consequences
The feature stays opt-in until the graphics session can move to core 1. The
classic board keeps its single-core default build.

## References
- https://github.com/xila-project/platforms/pull/201.
- https://github.com/xila-project/platforms/pull/246.
- https://github.com/xila-project/core/pull/856.
- https://github.com/xila-project/platforms/issues/208.
- https://github.com/xila-project/platforms/issues/209.
