# 0124. Keep the strings of the Wi-Fi driver log out of the image

- Status: Accepted
- Date: 2026-12-30
- Source: Recorded ([platforms#393](https://github.com/xila-project/platforms/issues/393))
- Crates: `xila-firmware-espressif`
- Review trigger: an update of `esp-radio` or `esp-wifi-sys`, a board that enables the feature `print-logs-from-driver` of `esp-radio`, or an esp-hal release that leaves these strings out itself

## Context

The Wi-Fi libraries of Espressif hold the format strings of their log in the
sections `.rodata_wlog_*`. The linker script of `esp-bootloader-esp-idf` 0.7.0
puts these sections in the flash image of each board with Wi-Fi: 29,724 bytes on
the ESP32-S3.

The firmware does not enable `print-logs-from-driver`. `esp-radio` then gives no
log function to the libraries. ESP-IDF leaves the strings out of the image when
its log is off.

## Decision

The linker script `examples/boards/wifi_log_strings.x` puts `.rodata_wlog_*` in a
section of the type `INFO`. The ELF file keeps the strings, but the image does
not. The build script passes it before `linkall.x`, because the linker gives an
input section to the first script that names it. All Espressif boards use it. It
has no effect on a board without Wi-Fi.

No code reads the strings:

- Six libraries of `esp-wifi-sys` 0.4.0 have such sections: `libnet80211.a`,
  `libpp.a`, `libcore.a`, `libespnow.a`, `libwapi.a` and `libmesh.a`. Each
  instruction that loads the address of a string gives it to the function
  `wifi_log` as the format. This is true for all 5,651 places on the ESP32, the
  ESP32-S3, the ESP32-C3 and the ESP32-C6. No data section holds such an address.
- `wifi_log` returns before it reads the format when the log function is absent.

The addresses of the strings are now near zero, where the chips have no memory.
If a later library reads a string, the board stops with an exception and does not
use wrong data.

The script also contains a check. With `print-logs-from-driver`, `esp-radio`
links the function `__esp_radio_log_writev`, and the linker stops with a message.
The symbol alone does not show the feature: GNU ld always takes it from
`libprintf.a`.

## Impact on the design priorities

Release images of 30 December 2026, in bytes.

| Board | Image before | Image after | Change |
|---|---:|---:|---:|
| WT32-SC01 Plus | 3,739,888 | 3,710,160 | -29,728 |
| ESP32-S3 generic | 1,662,000 | 1,645,856 | -16,144 |
| ESP32-C3 generic | 1,176,656 | 1,145,488 | -31,168 |
| ESP32 generic with Wi-Fi | 1,477,376 | 1,446,672 | -30,704 |

The heap, the stack and the static RAM do not change. The image can shrink by
more or less than the strings, because the image tool aligns the code to pages
of 64 KiB in the flash.

## Alternatives that were rejected

- A section of the type `NOLOAD` in the read-only data, as in ESP-IDF. It keeps
  addresses in the flash window for the strings, so a wrong read can return other
  data and stay hidden.
- The `/DISCARD/` section. The linker refuses it, because the code refers to the
  strings.
- Wait for a change in esp-hal. The script is short, and it is easy to remove
  later. The rule that puts the strings in flash is in `esp-bootloader-esp-idf`
  (`ld/sections/rodata.x`).

## Consequences

- A build that needs the log of the Wi-Fi driver must also remove the script from
  `examples/boards/build_support.rs`.
- Check the two facts above at each update of `esp-wifi-sys`.
- If an update gives the sections other names, the strings return to the image.
  Nothing reports this. Compare the image size at the update.

## References

- [0086. Keep the switch tables and merged constants of Espressif boards in flash](0086-keep-constants-of-espressif-boards-in-flash.md)
