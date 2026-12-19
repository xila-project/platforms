# 0072. Build esp-radio without Wi-Fi access point support

- Status: Accepted
- Date: 2026-12-18
- Source: Recorded ([Core#1288](https://github.com/xila-project/core/issues/1288), step 1)
- Crates: `xila-drivers-espressif`
- Review trigger: Xila implements access point mode in the Wi-Fi device contract (Core#1288), or esp-radio changes the cost of the option

## Context

esp-radio 1.0.0-rc.0 enables its `wifi_softap_support` configuration option by
default. It mirrors ESP-IDF's `CONFIG_ESP_WIFI_SOFTAP_SUPPORT` and costs about
30 KB of flash per Wi-Fi image. No Xila code uses the access point mode: the
Wi-Fi device contract has station commands only, and the Espressif driver
reports `access_point: 0` in its capabilities. The access point API of
esp-radio (`Config::AccessPoint`, `Interface::access_point`) is not called.

## Decision

Set `ESP_RADIO_CONFIG_WIFI_SOFTAP_SUPPORT=false` in the `[env]` section of
`.cargo/config.toml`, so every Cargo invocation in this repository builds
esp-radio without the access point code. Cargo's `[env]` does not override a
variable that the caller already set, so a build that needs the access point
can still export `ESP_RADIO_CONFIG_WIFI_SOFTAP_SUPPORT=true`.

Keep the option off until access point mode exists in the Wi-Fi device
contract (Core#1288). When that lands, the board that needs an access point
sets the variable in its own build, for example in
`tools/dev/build_espressif_image.sh` next to the `ESP_HAL_CONFIG_*` exports.

## Impact on the design priorities

Measured on 2026-12-18 with Rust 1.100.0 (esp toolchain), rebased on main
`c8f1626f`, each board built with and without the option in the same checkout.
"Application image" is the `espflash save-image` application binary that the
board build writes; "flash sections" is `.text` plus `.rodata` plus `.data` of
the firmware ELF; "static RAM" is `.data` plus `.bss` plus `.rwtext*`.

| Board | Application image, on to off (bytes) | Change (bytes) | Flash sections, on to off | Change | Static RAM, on to off | Change |
|---|---:|---:|---:|---:|---:|---:|
| WT32-SC01 Plus (default) | 2,823,440 to 2,791,840 | -31,600 | 2,822,037 to 2,790,449 | -31,588 | 236,676 to 236,568 | -108 |
| WT32-SC01 (Wi-Fi only) | 2,363,600 to 2,334,880 | -28,720 | 2,362,179 to 2,333,463 | -28,716 | 131,920 to 131,844 | -76 |
| ESP32-C3-DevKitM-1 (default, Wi-Fi) | 1,319,936 to 1,285,520 | -34,416 | 1,282,856 to 1,248,456 | -34,400 | 260,628 to 260,520 | -108 |

The WT32-SC01 Plus baseline here (2,823,440 bytes with the option on) differs
by 48 bytes from the 2,823,392 bytes measured for the same build of main in
another checkout: the firmware embeds its source paths through
`tools/dev/path_remapping.py`, and that checkout's directory name is three
characters shorter. The change of the option is the same in both checkouts.

- RAM: 76 to 108 fewer bytes of static data per board.
- Flash memory: 28,720 to 34,416 fewer bytes in the application image per
  Wi-Fi image. On the WT32-SC01 Plus that is 66.56% of the 4,194,304-byte
  firmware partition instead of 67.32%. These are all Wi-Fi images of this
  repository; the saving applies to each of them.
- CPU time: no change; the access point code never ran.
- Security and stability: station mode is unchanged. The option only replaces
  the access point parts of the driver with stubs.
- Maintainability: one variable in the shared Cargo configuration.

## Alternatives that were rejected

- Keep the esp-radio default: rejected. It links about 30 KB of unused access
  point code into every Wi-Fi image.
- Set the variable per board in `tools/dev/build_espressif_image.sh`: rejected.
  A plain `cargo check` or `cargo build` of a board crate would then use the
  esp-radio default and rebuild the driver with different settings, which
  thrashes the build cache and can confuse size measurements.

## Consequences

Wi-Fi images lose 28,720 to 34,416 bytes of flash. A future access point feature turns
the option back on where it is needed, and the Wi-Fi device contract of
Core#1288 must add the access point commands first.

## References

- [Core#1288](https://github.com/xila-project/core/issues/1288)
- esp-radio 1.0.0-rc.0 `esp_config.yml`, option `wifi_softap_support`
- `.cargo/config.toml`
