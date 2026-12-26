# ESP32-C6 development board

Firmware for a development board with an ESP32-C6 and a serial console only,
such as the ESP32-C6-DevKitC-1. The image needs no board wiring. See
[generic development boards](../README.md#generic-development-boards) for the
build and flash steps and for the properties that every generic image has.

| Property | Value |
|---|---|
| Console | UART0 at 115200 baud, TX GPIO16, RX GPIO17: the UART port of the development kit |
| Flash layout | 4 MiB: 2,496 KiB firmware at `0x20000`, 1,472 KiB LittleFS at `0x290000` |
| WebAssembly | Wasmi (`wasm-engine-wasmi`) and the package installer |
| Wi-Fi | Not available: the ESP32-C6 has no radio support in `drivers/espressif` yet |
| PSRAM | None: the ESP32-C6 has no PSRAM interface |
| Release files | With the console file transfer (`development_transfer`, [decision 0088](../../../documentation/decisions/0088-console-file-transfer-in-releases-without-a-network-path.md)). See [package installation](../README.md#install-a-package-without-a-network) |
| Image | 1,662,944 bytes, 65.1 % of the firmware partition |
| Static RAM | 288,952 bytes, including the 256 KiB heap reservation |

Measured with `release-embedded` and esp-hal 1.3.0 on 2026-12-23, with the
features of the release files. A build without the console file transfer is
39,328 bytes smaller and uses 240 bytes less static RAM. The board has not run
the image yet. A person must check the first boot on a board.

To build without an optional feature, pass `--no-default-features` and name
the features to keep:

```sh
mise run build:esp32-c6-generic -- --no-default-features --features log-ring,watchdog
```
