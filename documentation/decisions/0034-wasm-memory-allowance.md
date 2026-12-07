# 0034. Wasm memory growth allowance is set per board

- Status: Superseded by record 0042
- Date: 2026-11-27
- Source: Recorded (https://github.com/xila-project/platforms/issues/250)
- Crates: `xila-board-esp32-c6-qemu, xila-board-esp32-p4-function-ev-board, xila-board-esp32-s3-qemu, xila-board-wt32-sc01, xila-board-wt32-sc01-plus`
- Review trigger: issue #250 measures free contiguous memory at guest launch

## Context
The Wasm runner reserves each guest's linear memory once. A guest that omits a
maximum needs a board-specific allowance above its initial memory. Every guest
without a maximum reserves the full amount at launch.

## Decision
A guest that declares a maximum memory gets one fixed block of that size
(issue #250). A guest without a maximum gets one fixed block of its initial
memory plus a per-board allowance (issue #250). The allowances are 16 KiB on
the WT32-SC01 and 128 KiB on the WT32-SC01 Plus. They are 256 KiB on the
ESP32-P4 Function EV Board. They are 64 KiB on the ESP32-S3 QEMU example and
16 KiB on the ESP32-C6 QEMU example when Wasm is enabled. The Arduino Nano 33
BLE does not mount the Wasm runner.

## Impact on the design priorities
RAM: the allowance bounds what a guest without a maximum can reserve. The
per-board values keep the reservation small next to the available memory. An
example is 128 KiB against 2 MiB of PSRAM on the WT32-SC01 Plus. Flash memory,
CPU time: none. Stability: a fixed block avoids a growth failure at run time.
Measurements of free contiguous memory at launch are still open in issue #250.

## Alternatives that were rejected
One global allowance for every board. Rejected: the boards range from 192 KiB
of internal SRAM to 32 MiB of PSRAM. A single value is either too small for the
large boards or too large for the small ones. Standard 64 KiB page growth also
constrains the minimum useful value.

## Consequences
New boards pick their allowance when they mount the Wasm runner, and issue
#250 tracks measuring the real headroom.

## References
- https://github.com/xila-project/platforms/issues/250.
