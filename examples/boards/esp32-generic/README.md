# ESP32 development board

Firmware for a development board with an ESP32 and a serial console only, such
as the ESP32-DevKitC. The image needs no board wiring. See
[generic development boards](../README.md#generic-development-boards) for the
build and flash steps and for the properties that every generic image has.

| Property | Value |
|---|---|
| Console | UART0 at 115200 baud, TX GPIO1, RX GPIO3: the UART port of the development kit |
| Flash layout | 4 MiB: 2 MiB firmware at `0x10000`, 1,984 KiB LittleFS at `0x210000` |
| WebAssembly | WAMR classic (`wasm-engine-wamr`) and the package installer |
| Wi-Fi | Opt-in (`wifi` feature, `mise run check:esp32-generic-wifi`): it does not link with the WebAssembly features, as on the WT32-SC01. The Wi-Fi ELF takes about 1.6 MB of flash and leaves a 64,256-byte main stack |
| PSRAM | Not used. A WROVER module keeps its PSRAM unused (see below) |
| Release files | With the console file transfer (`development_transfer`, [decision 0088](../../../documentation/decisions/0088-console-file-transfer-in-releases-without-a-network-path.md)). See [package installation](../README.md#install-a-package-without-a-network) |
| Image | 1,266,608 bytes, 60.4 % of the firmware partition |
| Static RAM | 107,156 bytes, including the 96 KiB heap reservation. The main stack has 89,452 bytes |

Measured with `release-embedded` and esp-hal 1.3.0 on 2026-12-23, with the
features of the release files. A build without the console file transfer is
49,584 bytes smaller. The board has not run the image yet. A person must check
the first boot on a board.

## Packaged services

The optional `services` feature starts [packaged services](../../../firmware/espressif/README.md#packaged-services)
before login, each package with its own user. It is off by default.
Wi-Fi is off by default on this board and does not link with the WebAssembly
engines. A service that uses the network must be a built-in or native program.

## PSRAM

The classic ESP32 can use its PSRAM only with two workarounds: a fix for the
cache erratum CPU-3.9, and no compare-and-set instruction on PSRAM. The Rust
code of every ESP32 build already gets both from `.cargo/config.toml`, so the
Rust code is not affected. Only the C code (LittleFS, WAMR) is affected: this
image builds it with `-mdisable-hardware-atomics`, but without the cache fix,
which costs flash. esp-hal does not report at run time whether a module has
PSRAM. The image therefore leaves the PSRAM of a WROVER module unused. A board
crate with PSRAM stays possible, as the WT32-SC01 shows.

## Revisions

The image starts on chip revision v1.0 and later (`ESP_HAL_CONFIG_MIN_CHIP_REVISION`
is 100), like the WT32-SC01.

## Wi-Fi

Build the Wi-Fi firmware as an ELF with `mise run check:esp32-generic-wifi`. It
leaves out WebAssembly and the package installer, and it includes the packaged
services. A flash image of the
Wi-Fi build is not part of the release files.
