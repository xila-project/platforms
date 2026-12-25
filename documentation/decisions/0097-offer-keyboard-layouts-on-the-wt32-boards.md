# 0097. Offer keyboard layouts on the WT32 boards

- Status: Accepted
- Date: 2026-12-24
- Source: Recorded ([Core #1293](https://github.com/xila-project/core/issues/1293))
- Crates: `xila-firmware-espressif`, `xila-board-wt32-sc01`, `xila-board-wt32-sc01-plus`
- Review trigger: a WT32 board gets short of flash memory, or Core adds a layout

## Context

Core has AZERTY and QWERTZ pages for the system on-screen keyboard and a page
of accented letters (Core decision 0394). Settings lists the layouts of the
build. Each layout is a Cargo feature, and no board enables one. A user of a
touch screen therefore has QWERTY only.

The WT32-SC01 and the WT32-SC01 Plus are the boards that have a touch screen
and a graphical session.

## Decision

`xila-firmware-espressif` has the features `keyboard-azerty` and
`keyboard-qwertz`. Each one enables the Core layout and the Settings choice.
Both WT32 boards have the two features with the same names, on by default.

A layout needs the glyphs of its alphabet. The WT32-SC01 therefore gets the
French and German alphabets, which changes its row in
[decision 0046](0046-board-font-glyph-sets.md). The WT32-SC01 Plus has these
alphabets with `latin-glyphs`. With a layout on, it keeps the alphabet of that
layout when `latin-glyphs` is off.

## Impact on the design priorities

Flash memory: not measured on a board image. The sizes below come from other
builds. Core measured a probe on `thumbv7em-none-eabihf` (Core decision 0394),
and the two layouts of Settings on a 32-bit ARM target (Core issue 1293).

| Part | Bytes |
|---|---:|
| French and German glyph sets | 16,984 |
| Accent page, AZERTY and QWERTZ | 2,928 |
| Layout choice in Settings | 3,244 |

Core measured the glyph sets with the text sizes 10, 14, 18 and 28. The WT32
boards use 12, 16, 20 and 28, so their glyph sets are larger. These sizes are
not measured. With the sizes of Core, the sum is 23,156 bytes on the
WT32-SC01. The sum is 6,172 bytes on the WT32-SC01 Plus, which has the
glyphs. The images of 2026-12-23 were 903,664
bytes (WT32-SC01) and 809,168 bytes (WT32-SC01 Plus) below their flash budgets.

RAM: Core measured the same static RAM with and without the layouts.

## Alternatives that were rejected

- Layouts on the WT32-SC01 Plus only. The classic board has the space, and a
  French or German user of that board has the same need.
- Layouts off by default. A user of a released image cannot add a Cargo
  feature.

## Consequences

The language of the build selects the default layout. The user can select
another layout in Settings. To leave a layout out, build the firmware package
with `--no-default-features` and name the other features of the board.

## References

- https://github.com/xila-project/core/issues/1293.
- https://github.com/xila-project/core/pull/1405.
- https://github.com/xila-project/applications/pull/680.
