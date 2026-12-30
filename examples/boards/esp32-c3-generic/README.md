# ESP32-C3 development board

Firmware for a development board with an ESP32-C3 and a serial console only,
such as the ESP32-C3-DevKitM-1 and the ESP32-C3-DevKitC-02. The image needs no
board wiring. See [generic development boards](../README.md#generic-development-boards)
for the build and flash steps and for the properties that every generic image
has.

| Property | Value |
|---|---|
| Console | UART0 at 115200 baud, TX GPIO21, RX GPIO20: the UART port of the development kit |
| Flash layout | 4 MiB: 1,984 KiB firmware at `0x20000`, 1,984 KiB LittleFS at `0x210000` |
| WebAssembly | None: the ESP32-C3 has no atomic instructions, and `wasmi_core` does not build for it |
| Wi-Fi | Yes, with the `wifi` shell command (`wifi` feature) |
| PSRAM | None: the ESP32-C3 has no PSRAM interface |
| Image | 1,192,976 bytes, 58.7 % of the firmware partition |
| Static RAM | 257,284 bytes, including the 212 KiB heap reservation and 11,600 bytes of code in RAM. The main stack has 63,224 bytes |

Measured with `release-embedded` and esp-hal 1.3.0 on 2026-12-30.

The board crate replaces `esp32-c3-devkitm-1`. The image and the layout are
the same, so a flashed board keeps its files. A person must still check the
first boot and a Wi-Fi connection on a board
([platforms#455](https://github.com/xila-project/platforms/issues/455)).

To build without Wi-Fi, run:

```sh
mise run build:esp32-c3-generic -- --no-default-features --features log-ring,watchdog
```

## Optional features

These features are off by default:

| Feature | Adds |
|---|---|
| `services` | [Packaged services](#packaged-services) |
| `secure-shell-server` | The [SSH server](../README.md#ssh-server). It also enables `wifi` and `terminal-interrupt` |
| `terminal-interrupt` | Control+C stops the foreground command, on the console and in an SSH session |

## Packaged services

The optional `services` feature starts [packaged services](../../../firmware/espressif/README.md#packaged-services)
before login, each package with its own user. It is off by default. This board can start built-in
executables only. It has no WebAssembly runtime.
