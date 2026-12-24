# 0046. Each board chooses its font glyph sets

- Status: Accepted. [0097](0097-offer-keyboard-layouts-on-the-wt32-boards.md)
  adds the French and German sets to `wt32-sc01`.
- Date: 2026-12-08
- Source: Recorded (https://github.com/xila-project/platforms/issues/366)
- Crates: `xila-board-wt32-sc01-plus`, `xila-native-example`, `xila-wasm-example`
- Review trigger: a board with graphics gets short of flash memory, or users report placeholder rectangles in names

## Context

Core builds the fonts for the alphabets that a board ships (Core decision 0356).
A glyph set outside the locale is a Cargo feature, `graphics_glyphs_<name>` on
the `xila` crate. Without one, an English build draws a placeholder rectangle
for a letter such as `é` in a file name or a network name.

Platforms has its own LVGL header, `config/lvgl/lv_conf.h`. It also linked the
Montserrat 14 of LVGL, next to the generated one.

## Decision

| Board | Glyph set features |
|---|---|
| `wt32-sc01` | none |
| `wt32-sc01-plus` | French, German, Spanish, Italian, Portuguese, Polish, behind the default `latin-glyphs` feature |
| `esp32-s3-qemu` | none |
| `examples/native`, `examples/wasm` | the six above and Cyrillic |

The boards without graphics have no fonts. A build of one locale
(`EMBEDDED_I18N_LOCALE`) has the alphabet of its language without a feature.

The LVGL header makes the generated Montserrat 14 the default font and does not
link the LVGL copy.

## Impact on the design priorities

Flash memory: the six Latin features add 29,840 bytes to the WT32-SC01 Plus
image (measured on 2026-12-08). The header change removes 13,664 bytes from the
WT32-SC01 image. RAM, CPU time: none measured.

## Alternatives that were rejected

- All seven features on the WT32-SC01 Plus. Cyrillic about doubles the cost:
  Core measured 32,984 bytes for the six Latin sets and 71,892 bytes with
  Cyrillic (platforms#366).
- The Latin features on the classic WT32-SC01. The six Latin sets cost about
  30 KB on the WT32-SC01 Plus. With the package installer enabled by default
  (platforms#375), the classic board has 313,264 bytes free in its factory
  partition and 51,120 bytes below its flash budget. Keep space in that budget
  for the watchdog (platforms#361). The seeded applications ship English text.
  Revisit when a seeded application ships a language with accented letters.

## Consequences

A name with a letter outside the glyph set draws a placeholder rectangle. A
change of `config/lvgl/lv_conf.h` in Core that renames a generated font needs
the same change here.

## References

- https://github.com/xila-project/platforms/issues/366.
- https://github.com/xila-project/core/pull/1135.
- `config/lvgl/lv_conf.h`, `examples/boards/README.md`.
