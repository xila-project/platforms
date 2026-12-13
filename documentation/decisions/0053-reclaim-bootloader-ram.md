# 0053. Use reclaimed bootloader SRAM for the Espressif heap

- Status: Accepted
- Date: 2026-12-08
- Source: Recorded (https://github.com/xila-project/platforms/issues/392)
- Crates: `xila-firmware-espressif`, `xila-drivers-espressif`
- Review trigger: esp-hal changes its linker layout or accepts reclaimed ESP32-P4 memory for direct memory access (DMA)

## Context

The second-stage bootloader releases its SRAM when it starts the application.
The classic WT32-SC01 already uses this SRAM for the heap. On the other
Espressif boards, it was unused except for a 48 KiB arena for native
executable images when `native-dev` was enabled.

## Decision

Register a second internal heap region in `.dram2_uninit` at boot.
When `native-dev` is enabled, reserve the executable arena first in the size
calculation and give only the remaining bytes to the heap. The linker keeps
the two reservations separate. Both internal regions have the same capabilities
except on ESP32-P4. Its esp-hal DMA checks reject the reclaimed addresses, so
the allocator excludes this region from DMA requests (platforms#397).
On RISC-V the reclaimed region lies outside the data ranges protected
against instruction fetch (platforms#399).

The firmware never starts the second CPU. On the ESP32-S3 and ESP32-P4, the
top 8 KiB of the reclaimed SRAM is the stack that the ROM gives the second
CPU when it starts, so it is free only while the second CPU stays off.
esp-bootloader-esp-idf 0.7.0 leaves these 8 KiB out of
`RECLAIMED_MEMORY_SIZE`. The firmware takes the size of the reclaimed
reservation from `esp_bootloader_esp_idf::RECLAIMED_MEMORY_SIZE` since the
upgrade to esp-hal 1.3 (platforms#413). The sizes are 98,768 bytes on the ESP32,
65,536 on the ESP32-C6, 65,552 on the ESP32-S3 and 61,440 on the ESP32-P4.

## Impact on the design priorities

The WT32-SC01 Plus gains 65,552 bytes of internal heap in its default build (73,744 bytes before the upgrade to esp-hal 1.3, which keeps the top 8 KiB for the second CPU).
The allocator needs state for one additional heap region. The linker places
the reclaimed reservation in SRAM that the firmware image does not load.

## Alternatives that were rejected

A fixed buffer would recover the same space but would limit its use to one
driver. Reducing the ESP32-S3 data cache needs separate measurements of
application and file system performance.

## Consequences

The ESP32-C3 adds the full 66,320 bytes of reclaimed SRAM to its heap
([platforms#455](https://github.com/xila-project/platforms/issues/455)).
The boot log reports the reclaimed internal heap as region 1. When a board
provides external PSRAM, the boot log reports it as region 2.

## References

- https://github.com/xila-project/platforms/issues/392
- https://github.com/xila-project/platforms/issues/397
- [0025. Executable memory for native executables per target](0025-executable-memory.md)
