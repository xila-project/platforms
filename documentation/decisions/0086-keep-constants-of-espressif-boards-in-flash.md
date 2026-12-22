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
`.text`, `.rodata` and `.rwtext`. It has no rule for `.rodata.wifi`,
`.rwtext.wifi`, `.trap` and `.flash.appdesc`. LLD, which links the RISC-V boards,
sees every direct reference. GNU ld, which links the Xtensa boards, does not see
references to local symbols (decision 0052). A disassembly of the images of the
ESP32-C3, the ESP32-C6 and the ESP32-P4 on 2026-12-28 showed no direct reference
from `.rwtext.checked` to one of the four sections without a rule.

## Decision

- `tools/dev/build_espressif_image.sh` sets the option to `false` for every
  Espressif board.
- Each Xtensa build runs `tools/ci/flash_cache_references.py` on the ELF
  (decision 0052). It reads the literals and the direct calls of
  `.rwtext.checked`. It fails if one of them is an address in flash, or in
  `.rwtext`, whose code can use flash.

Code in `.rwtext` and `.rwtext.wifi` can now read more constants in flash. This
code does not run while the caches are off for a flash write: esp-hal first masks
the interrupts, and the second core is not started (decision 0074). The light
sleep of the WT32-SC01 Plus runs from `.rwtext`, but esp-hal does not suspend the
caches of the ESP32-S3 for it, and its functions `sleep_transition` and
`start_sleep` read no new constant in flash. No other board uses light sleep.

## Impact on the design priorities

Measured on 2026-12-28 on Platforms `f9026e7e`, Rust 1.100.0, with the settings of
the release images, in bytes. Only this option differs between two values:

| Board | Static RAM before | Static RAM after | Difference | Image before | Image after | Difference |
|---|---:|---:|---:|---:|---:|---:|
| ESP32-C6 generic | 288,212 | 275,184 | -13,028 | 1,612,720 | 1,613,904 | +1,184 |
| WT32-SC01 Plus with verified HTTPS and the account commands | 294,384 | 283,488 | -10,896 | 3,598,864 | 3,599,744 | +880 |
| WT32-SC01 Plus | 287,500 | 278,844 | -8,656 | 2,678,272 | 2,678,256 | -16 |
| ESP32-S3 generic | 276,720 | 270,912 | -5,808 | 1,626,768 | 1,626,752 | -16 |
| ESP32-C3 generic | 262,532 | 258,936 | -3,596 | 1,193,152 | 1,193,152 | 0 |
| ESP32-P4 Function EV Board | 289,000 | 285,984 | -3,016 | 591,568 | 591,552 | -16 |

The boards with the classic ESP32 (WT32-SC01, ESP32-2432S028R and ESP32 generic)
already had the option off.

The compiler does not outline the same code in each build of the ESP32-C6: a second
build with the option off had 1,612,720 bytes, the same as the build before.

A switch table or constant that is not in the flash cache takes longer to
read. This effect was not measured.

## Alternatives that were rejected

- Keep the constants in RAM. The cost is above, and RAM is the first design
  priority.
- Test on the board only. A test finds a violation only when it runs the code
  that contains it.

## Consequences

The check has limits, for example an address that the code calculates or reads
from RAM. Decision 0052 lists them in "What the link check covers". A test on a
board remains necessary for a new version of esp-hal. On 2026-12-28 a WT32-SC01
Plus with esp-hal 1.3 and the option off passed these tests: storage writes with
Wi-Fi traffic (632 seconds and 24.1 MB, then 13 minutes and 16.8 MB), 759 light
sleeps with 733 writes after a wake, and 10 restarts. The other boards whose setting changes here, the ESP32-S3 generic board
and the boards with RISC-V, have not run with the option off on hardware.
