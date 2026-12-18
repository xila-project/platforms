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

Measured on 2026-12-18 with Rust 1.100.0 (esp toolchain), WT32-SC01 Plus
default build, with and without the option, in the same checkout.

| Metric | softap on (main) | softap off | Change |
|---|---:|---:|---:|
| Application image (bytes) | 2,823,440 of 4,194,304 | 2,791,856 | -31,584 |
| Flash sections, text+rodata+data (bytes) | 2,822,045 | 2,790,457 | -31,588 |
| Static RAM, data+bss (bytes) | 236,668 | 236,560 | -108 |

- RAM: 108 fewer bytes of static data.
- Flash memory: 31,584 fewer bytes in the application image, 66.56% of the
  firmware partition instead of 67.32%. The saving applies to every Wi-Fi
  image: the WT32-SC01 Plus default build, the classic WT32-SC01 Wi-Fi build
  and the ESP32-C3-DevKitM-1 Wi-Fi build.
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

Wi-Fi images lose about 31 KB of flash. A future access point feature turns
the option back on where it is needed, and the Wi-Fi device contract of
Core#1288 must add the access point commands first.

## References

- [Core#1288](https://github.com/xila-project/core/issues/1288)
- esp-radio 1.0.0-rc.0 `esp_config.yml`, option `wifi_softap_support`
- `.cargo/config.toml`
