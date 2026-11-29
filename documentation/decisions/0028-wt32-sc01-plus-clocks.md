# 0028. WT32-SC01 Plus clocks: 240 MHz CPU and 80 MHz memories

- Status: Accepted
- Date: 2026-11-23
- Source: Recorded (https://github.com/xila-project/platforms/pull/185)
- Crates: `xila-board-wt32-sc01-plus`
- Review trigger: a timing-dependent peripheral breaks, or the power and heat budget at 240 MHz changes

## Context
The WT32-SC01 Plus felt slow when launching and switching applications.
esp-hal's default configuration left the CPU at 80 MHz and the PSRAM at
40 MHz. The boot loader ran the flash at 40 MHz in DIO mode.

## Decision
The board crate runs the CPU at 240 MHz (`CpuClock::_240MHz`), the chip
maximum. It keeps the 480 MHz PLL that the USB controller needs. It runs the
quad PSRAM at 80 MHz (`SpiRamFreq::Freq80m`). The flash runs in QIO mode at
80 MHz from the boot loader (`--flash-mode qio --flash-freq 80mhz` in the
image script). The changes stay inside the board crate, the image script and
the README. A `boot-benchmark` Cargo feature logs the clocks and fixed
workloads once at boot. It is off by default.

## Impact on the design priorities
CPU time, measured on the board: the CPU loop ran 2.7 times faster. The flash
read ran 1.8 times faster. The PSRAM transfers ran about twice as fast
(platforms#185). Flash memory, measured with `release-embedded`: the default
build uses 3,258,256 of the 4,194,304 factory bytes (77.7%), and the
`boot-benchmark` build 3,522,192 bytes (84.0%) (platforms#185). Power and heat:
the active current rises at 240 MHz, as in every default ESP-IDF project on this
chip. RAM: none.

## Alternatives that were rejected
120 MHz PSRAM. Rejected: 120 MHz needs a phase calibration that esp-hal does
not implement. The default clocks. Rejected by the measurements above.

## Consequences
The boot loader header stays DIO, because the ROM cannot boot a QIO-marked
header. The application header is QIO at 80 MHz. A raw write of the merged
flash image at offset zero overwrites the storage partition.

## References
- https://github.com/xila-project/platforms/pull/185.
