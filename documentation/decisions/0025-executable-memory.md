# 0025. Executable memory for native executables per target

- Status: Accepted
- Date: 2026-11-22
- Source: Recorded (https://github.com/xila-project/platforms/pull/158)
- Crates: `xila-drivers-std, xila-drivers-nordic, xila-drivers-espressif`
- Review trigger: a new target needs an ExecutableMemory implementation (issue #115) or W^X fails on a host

## Context
Native executables load at runtime into memory that the processor can execute;
each target needs its own placement and cache synchronization (issue #115).

## Decision
Each driver implements Core's `ExecutableMemory` contract. On Unix hosts
(`drivers/std`) one anonymous mapping serves each image. The mapping is set page
by page. The permissions are read and execute, read and write, read only, or no
access. A page that would need write and execute fails finalization (W^X). The
check runs before any permission change. AArch64 cleans the data cache and
invalidates the instruction cache. On the nRF52840 (`drivers/nordic`) images
come from the SRAM heap. Finalization issues a data synchronization barrier
(DSB) and an instruction synchronization barrier (ISB). On the RISC-V
Espressif chips (C5, C6, C61, H2, P4) a dedicated arena backs the images. The
arena lies outside the ranges locked by the physical memory protection
(PMP), for example in `.dram2_uninit`.
Finalization runs `fence` and `fence.i`. On the ESP32-S2 and ESP32-S3 (Xtensa,
split buses) allocations round up to 4-byte alignment and size. The region is
mirrored from the data bus to the instruction RAM alias on `finish_writes`.
Instruction fetch is synchronized with `memw` and `isync` (platforms#158,
platforms#242).

## Impact on the design priorities
Security: W^X on hosts; on the microcontrollers the placement keeps executable
pages out of the firmware's own regions. Stability: cache and bus
synchronization prevents executing stale bytes. RAM, flash memory: the arenas
are small and explicit (for example 48 KiB on the C6 QEMU board). CPU time: not
measured.

## Alternatives that were rejected
Executing from the general heap. Rejected because nothing separates code from
data, and a W^X policy is impossible.

## Consequences
The `native-dev` and `native-linked` features register the handler in the
example firmwares; the QEMU smoke test runs a self-test stub through the arena
(platforms#242).

## References
- https://github.com/xila-project/platforms/pull/158.
- https://github.com/xila-project/platforms/pull/242.
- https://github.com/xila-project/platforms/issues/115.
- `drivers/espressif/src/executable_memory.rs`.
