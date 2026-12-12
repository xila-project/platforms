# 0017. PSRAM joins the global heap on Espressif boards

- Status: Accepted
- Date: 2026-11-18
- Source: Recorded (https://github.com/xila-project/platforms/pull/100)
- Crates: `xila-drivers-espressif`
- Review trigger: issue #210 measures the cost of PSRAM in the heap

## Context
Espressif boards carry PSRAM (external RAM) in addition to the internal SRAM.
Keeping PSRAM out of the global heap left the system on 192 KiB of internal
SRAM. That was on the classic WT32-SC01, while 4 MiB of PSRAM were idle.

## Decision
Each of the 11 supported Espressif chips registers its internal SRAM in the
memory manager at startup. Boards also register the exclusive PSRAM mapping that
esp-hal returns (platforms#100). Requests of 4 KiB or more prefer PSRAM and
fall back to SRAM; smaller requests prefer SRAM. Cache-off data stays in
internal SRAM, and the HAL's per-region DMA constraints apply. On the classic
WT32-SC01 the PSRAM is added to the global heap, so the heap grows from 192 KiB
to 4288 KiB (platforms#203).

## Impact on the design priorities
RAM: +4 MiB on the classic board. Measured on the board (classic WT32-SC01,
ESP32 revision v1.0, firmware c84e288, platforms#203): the heap is 4,390,912
bytes with 4,328,424 bytes free, and the main stack high-water mark is 23,632
of 79,348 bytes. Flash memory, CPU time: none. Stability: PSRAM in the heap
requires the atomics and cache workarounds of 0029, otherwise a race there
would be silent. Maintainability: one allocation policy in the memory manager
instead of per-driver heaps. The cost of PSRAM in the heap is not measured
(issue #210).

## Alternatives that were rejected
A separate PSRAM heap used only by a self-test. Rejected because the system
still ran on 192 KiB while 4 MiB sat idle.

## Consequences
Allocations of 4 KiB or more land in PSRAM on the boards that have it. Drivers
that need internal memory ask for it explicitly. An example is the Wi-Fi
allocations.

## References
- https://github.com/xila-project/platforms/pull/100.
- https://github.com/xila-project/platforms/pull/203.
- `drivers/espressif/src/memory.rs`.
