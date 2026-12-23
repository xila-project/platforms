# 0086. Keep the switch tables and merged constants of Espressif boards in flash

- Status: Accepted
- Date: 2026-12-22
- Source: Recorded in [platforms#359](https://github.com/xila-project/platforms/issues/359) and [platforms#439](https://github.com/xila-project/platforms/issues/439)
- Crates: `firmware/espressif`
- Review trigger: esp-hal links the Xtensa boards with a linker that sees references to local symbols, or a measurement on a board shows that a constant in flash makes a function too slow.

## Context

esp-hal copies switch tables and merged constants (`.rodata..Lswitch.table.*`,
`.rodata.cst*`) to internal RAM by default. The option
`ESP_HAL_CONFIG_PLACE_SWITCH_TABLES_IN_RAM` controls this. The classic ESP32
boards already set it to `false` (#359). The other boards kept the default,
because a constant in flash is not available while the flash cache is off. A
read at that time crashes the board.

esp-hal 1.3 places all code that runs with the cache off in
`.rwtext.checked`. Its linker script rejects a reference from this section to
flash. LLD, which links the RISC-V boards, sees every direct reference. GNU
ld, which links the Xtensa boards, does not see references to local symbols
(decision 0052).

## Decision

- `tools/dev/build_espressif_image.sh` sets the option to `false` for every
  Espressif board.
- Each Xtensa build runs `tools/dev/flash_cache_off.py` on the ELF. It reads the
  literals and the direct calls of `.rwtext.checked`. It fails if one of them
  is an address in a section in flash, or in `.rwtext`, whose code can use flash.

## Impact on the design priorities

Local builds on 2026-12-22, Platforms `03902a5` with Core `cfe0b719`, Rust
1.100.0, in bytes. Flash is `.text`, `.rodata` and `.data`:

| Board | Static RAM before | Static RAM after | Difference | Flash difference |
|---|---:|---:|---:|---:|
| ESP32-C6 generic | 288,656 | 275,324 | -13,332 | -13,240 |
| WT32-SC01 Plus | 290,740 | 279,580 | -11,160 | 0 |
| ESP32-S3 generic | 278,180 | 271,652 | -6,528 | -8 |
| ESP32-C3 generic | 263,628 | 259,608 | -4,020 | +80 |
| ESP32-P4 Function EV Board | 289,088 | 285,976 | -3,112 | +24 |
| WT32-SC01 and ESP32 generic | | | 0 | 0 |

The classic ESP32 boards already had the option off.

A switch table or constant that is not in the flash cache takes longer to
read. This effect was not measured.

## Alternatives that were rejected

- Keep the constants in RAM. The cost is above, and RAM is the first design
  priority.
- Test on the board only. A test finds a violation only when it runs the code
  that contains it.

## Consequences

The check does not see an address that the code computes, or a pointer that it
reads from RAM. A test on a board remains necessary for a new version of
esp-hal. On 2026-12-11 a WT32-SC01 and a WT32-SC01 Plus started with the option
off and answered the console after 600 seconds (#359). That was before esp-hal
1.3. The other boards have not run with the option off on hardware.
