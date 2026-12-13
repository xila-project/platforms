# 0054. STM32F746G-DISCO: storage, memory and emulator

- Status: Accepted
- Date: 2026-12-13
- Source: Recorded (https://github.com/xila-project/platforms/issues/457)
- Crates: `xila-drivers-stmicroelectronics`, `xila-board-stm32f746g-discovery`
- Review trigger: a test on a board contradicts the emulator, a driver uses
  direct memory access, or the firmware gets a display

## Context

The board has an STM32F746NG (Cortex-M7, 320 KiB of SRAM, 1 MiB of internal
flash), a 16 MiB QSPI flash and 8 MiB of SDRAM. No test on hardware is possible
yet. The internal flash has sectors of 32 KiB, 128 KiB and 256 KiB.

## Decision

- The drivers use `embassy-stm32`.
- LittleFS takes the whole QSPI flash, with 4 KiB blocks. The internal flash
  holds the firmware only.
- The internal SRAM is the first heap region. The SDRAM is a second region,
  behind the `sdram` feature, which the board enables. It takes the allocations
  of 4 KiB or more. It offers no execution and no direct memory access.
  The SDRAM clock is 72 MHz: the FMC allows at most 100 MHz, and it divides
  the 216 MHz bus clock by two or three.
- No heap region offers direct memory access, because the data cache covers
  both.
- The memory protection unit marks the SDRAM as cached normal memory without
  execution. It closes the areas without a memory that the Cortex-M7 can read
  speculatively: the NOR and PSRAM banks of the FMC, and the memory-mapped QSPI
  area. The caches are on.
- Renode runs the unchanged firmware. An overlay adds a QSPI controller and a
  flash model, which the Renode platform of this microcontroller lacks. CI
  boots the firmware, logs in, reboots and reads a file back.
- The watchdog stays off until a test on a board confirms it.

## Impact on the design priorities

RAM: the SDRAM adds 8 MiB of heap for one region descriptor in the allocator.
Flash memory: the headless firmware takes 367,000 bytes of 1 MiB (2026-12-13).
Static RAM is 1,672 bytes. CPU time: a subsector erase blocks the executor for
250 ms typically and 800 ms at most. Stability: the emulator checks the startup,
the storage and the console. It does not check the clocks, the SDRAM timing, the
flash timing or the caches.

## Alternatives that were rejected

- LittleFS in the internal flash: the smallest sector is 32 KiB, and the file
  system and the firmware would share 1 MiB.
- Read, modify and write in the block device: LittleFS erases a block before it
  programs the block, so the code has no user.
- SDRAM as the only heap: it is slower than the internal SRAM, and a fault in
  its initialization would stop the system.

## Consequences

The first start formats the QSPI flash, and the factory demonstration data that
it holds is lost. A driver that uses direct memory access must keep its buffers
in memory that is not cached, or maintain the data cache. The firmware
loads no native code. A firmware that does must clean the data cache and
invalidate the instruction cache before the code runs.

## References

- https://github.com/xila-project/platforms/issues/457
- https://github.com/xila-project/platforms/issues/464 (display and touch)
- https://github.com/xila-project/platforms/issues/465 (checks on a board)
- [0005. Board portfolio](0005-board-portfolio.md)
- [0039. nanoflash owns board layouts and flashing](0039-nanoflash-board-flashing.md)
