# 0123. Run the performance code of Wi-Fi from the flash

- Status: Accepted (supersedes the placement of the Wi-Fi code in 0052)
- Date: 2026-12-30
- Source: Recorded ([platforms#393](https://github.com/xila-project/platforms/issues/393))
- Crates: `xila-firmware-espressif`
- Review trigger: an update of `esp-radio` or `esp-wifi-sys`, a chip with Wi-Fi 6 that enables Wi-Fi, a product that needs more Wi-Fi speed, or esp-hal options for each group of this code

## Context

The Wi-Fi libraries of Espressif keep some functions in the internal RAM for
speed only. On the ESP32-S3 and the RISC-V chips, code and data share this RAM.
The option `ESP_HAL_CONFIG_PLACE_WIFI_FAST_PATH_IN_FLASH` of esp-hal keeps these
functions in the flash. Decision 0052 left it off until its cost was measured.

## Decision

`tools/dev/build_espressif_image.sh` sets the option for the ESP32-S3, the
ESP32-C3 and the ESP32-C6. The internal heap of a firmware with Wi-Fi grows from
188 KiB to 212 KiB. Without the larger heap, the linker gives all the bytes to
the main stack. The ESP32 keeps the code in RAM: its RAM for code is separate, so
the option gives nothing to the heap or the stack.

The moved code never runs while the flash cache is off. `esp_hal::flash` masks
the interrupts, including those of Wi-Fi, for the time without the cache, and no
firmware starts the second core.

## Impact on the design priorities

WT32-SC01 Plus, release images of 30 December 2026, in bytes:

| | Before | After | Change |
|---|---:|---:|---:|
| Code in internal RAM | 54,268 | 30,004 | -24,264 |
| Internal heap region | 192,512 | 217,088 | +24,576 |
| Main stack | 58,352 | 58,048 | -304 |
| Image | 3,739,888 | 3,758,064 | +18,176 |

A TCP connection received 130 KB/s in place of 154 KB/s (mean of nine runs, 27
and 28 December 2026). The supply current with a connected radio is not measured.

## References

- [0052. Move the Espressif boards to esp-hal 1.3 and build esp-hal at opt-level 2 where it needs it](0052-esp-hal-1-3-with-optimized-hal-code.md)
- [0074. Access the Espressif flash through `esp_hal::flash`](0074-espressif-flash-access-through-esp-hal.md)
- [esp-hal#6993](https://github.com/esp-rs/esp-hal/pull/6993)
