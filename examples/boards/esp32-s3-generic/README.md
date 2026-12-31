# ESP32-S3 development board

Firmware for a development board with an ESP32-S3 and a serial console only,
such as the ESP32-S3-DevKitC-1. The image needs no board wiring. See
[generic development boards](../README.md#generic-development-boards) for the
build and flash steps and for the properties that every generic image has.

| Property | Value |
|---|---|
| Console | UART0 at 115200 baud, TX GPIO43, RX GPIO44: the UART port of the development kit (not the native USB port) |
| Flash layout | 4 MiB: 3,008 KiB firmware at `0x20000`, 960 KiB LittleFS at `0x310000` |
| WebAssembly | WAMR classic (`wasm-engine-wamr`) and the package installer |
| Wi-Fi | Yes, with the `wifi` shell command (`wifi` feature, on by default) |
| PSRAM | Not used by default. Opt-in `psram` feature, see below |
| CPU clock | 240 MHz |
| Release files | With the console file transfer (`console_management`, [decision 0088](../../../documentation/decisions/0088-console-file-transfer-in-releases-without-a-network-path.md)). See [package installation](../README.md#install-a-package-without-a-network) |
| Image | 1,807,136 bytes, 58.7 % of the firmware partition |
| Static RAM | 278,108 bytes: 233,340 bytes of data, including the heap reservation of that date (188 KiB, now 212 KiB), and 44,768 bytes of code in the shared internal RAM. The main stack has 63,648 bytes |

Measured with `release-embedded` and esp-hal 1.3.0 on 2026-12-23, with the
features of the release files. A build without the console file transfer is
49,296 bytes smaller and uses 240 bytes less static RAM.

On 2026-12-30, with the default features and the 212 KiB heap, the image was
1,668,960 bytes and the main stack was 70,472 bytes.

On 2026-12-21, with the default features, the image was 1,823,456 bytes and the
main stack was 63,616 bytes. The build with PSRAM detection on was then
1,835,520 bytes (12,064 bytes larger) and left a main stack of 59,984 bytes.

## Packaged services

The optional `services` feature starts [packaged services](../../../firmware/espressif/README.md#packaged-services)
before login, each package with its own user. It is off by default.

## Sensor Node

The features `gpio`, `mqtt` and `one_wire` are off by default. The image needs
them, and `services`, to run the Sensor Node service without a screen.
`console_management` lets `xila device push` send the package to the board
(see [package installation](../README.md#install-a-package-without-a-network)).
Build with the five features:

```sh
mise run build:esp32-s3-generic -- --features console_management,services,gpio,mqtt,one_wire
```

Flash this image with the command below. Do not use
`mise run flash:esp32-s3-generic`: it builds the default image again and
replaces this one.

```sh
nanoflash flash --board examples/boards/esp32-s3-generic/manifest.toml --port "$FLASH_PORT"
```

This image has no `transport_layer_security` feature, so the MQTT password
crosses the network in clear text.

| Feature | Adds |
|---|---|
| `console_management` | The `transfer` executable of the console file transfer |
| `services` | [Packaged services](#packaged-services) |
| `secure-shell-server` | The [SSH server](../README.md#ssh-server). It also enables `wifi` and `terminal-interrupt` |
| `gpio` | `/devices/gpio/pin<number>` for GPIO1, 2, 4 to 18 and 21 |
| `one_wire` | `/devices/one_wire/one_wire0` on GPIO7, which is then not a GPIO device. The bus needs a pull-up resistor of 4.7 kΩ to 3.3 V |
| `mqtt` | The MQTT client device. It also enables `wifi` |

The controller does not expose the strapping pins, the pins of the flash and of
the PSRAM, USB, JTAG, the console and the RGB LED. The continuous integration
reports the flash and static RAM that these features add. Nothing has run on a
board yet.

## Flash

The image uses dual I/O flash at the speed that the bootloader sets. Modules
with octal flash, for example the ESP32-S3-WROOM-2, are not supported. The
layout needs 4 MiB of flash. A module with more flash works, and Xila leaves
the rest unused.

## PSRAM

The `psram` feature is off in the default and in the release image. With the
feature, esp-hal starts the PSRAM in its automatic mode. It tries octal PSRAM
first, then quad PSRAM, and it measures the size. The memory runs at 40 MHz,
like the flash that the bootloader sets. When PSRAM is found, the firmware
adds it to the heap, runs the self-test of `firmware::psram_self_test` and
raises the WebAssembly limits. The WT32-SC01 Plus runs its quad PSRAM at
80 MHz with a fixed mode.

The feature is opt-in because the automatic mode of esp-hal 1.3.0 is not safe
for a module that cannot be identified in advance:

- A module without PSRAM leaves the flash controller in a slow mode and changes
  SPI1.
- The quad detection accepts any identifier except 0xFFFFFF, so a module
  without PSRAM can look like a module with it.

Nothing has run on a module yet. The tracking issue
[platforms#606](https://github.com/xila-project/platforms/issues/606)
records these findings and the hardware test that must pass before the feature
can be on by default: one module without PSRAM, one with quad PSRAM and one
with octal PSRAM, each with a format and a write of the storage partition.

To build with PSRAM:

```sh
mise run build:esp32-s3-generic -- --features psram
```

The build disables the compare-and-set instruction for every feature set, as
the WT32-SC01 Plus does, because PSRAM does not support it. The build script
checks the ELF. The feature costs flash and code in RAM for the PSRAM setup of
esp-hal and its self-test: 12,064 bytes of flash and 3,632 bytes of main stack
(measured on 2026-12-21).

## Emulator

The default image does not run to the shell in Espressif's QEMU. The emulator
has no Wi-Fi radio, and the image starts the radio. The image boots in QEMU as
far as the Wi-Fi registration (startup, LittleFS format, random generator).
With the `psram` feature, QEMU reports a PSRAM of 2 MiB that it does not map,
and the firmware stops with an address error at the first access. The
[`esp32-s3-qemu`](../esp32-s3-qemu) board stays the emulator test of the shared
firmware.
