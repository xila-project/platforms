# ESP32-S3 development board

Firmware for a development board with an ESP32-S3 and a serial console only,
such as the ESP32-S3-DevKitC-1. The image needs no board wiring. See
[generic development boards](../README.md#generic-development-boards) for the
build and flash steps and for the properties that every generic image has.

| Property | Value |
|---|---|
| Console | UART0 at 115200 baud, TX GPIO43, RX GPIO44: the UART port of the development kit (not the native USB port) |
| Flash layout | 4 MiB: 3 MiB firmware at `0x10000`, 960 KiB LittleFS at `0x310000` |
| WebAssembly | WAMR classic (`wasm-engine-wamr`) and the package installer |
| Wi-Fi | Yes, with the `wifi` shell command |
| PSRAM | Detected at run time (`psram` feature, on by default) |
| CPU clock | 240 MHz |
| Image | 1,835,520 bytes, 58.3 % of the firmware partition |
| Static RAM | 233,500 bytes, including the 188 KiB heap reservation. The main stack has 59,984 bytes |

Measured with `release-embedded` and esp-hal 1.3.0 on 2026-12-20.

## PSRAM

With the `psram` feature, esp-hal starts the PSRAM in its automatic mode. It
tries octal PSRAM first, then quad PSRAM, and it measures the size. The memory
runs at 40 MHz, like the flash that the bootloader sets, so that no module
needs a timing calibration. The WT32-SC01 Plus runs its quad PSRAM at 80 MHz
with a fixed mode. A module without PSRAM gives a size of zero, and the heap
and the WebAssembly limits stay internal. When PSRAM is found, the firmware
adds it to the heap, runs the self-test of `firmware::psram_self_test` and
raises the WebAssembly limits.

The build uses the same atomics rule as the WT32-SC01 Plus: no code takes the
compare-and-set instruction, because PSRAM does not support it. The build
script checks the ELF.

esp-hal documents the automatic mode as not entirely reliable. Nothing has run
on a module yet. The `psram` feature costs about 3 KB of flash and of code in
RAM (measured on 2026-12-20: the build without it is 3.2 KB smaller in code and
leaves 3,008 bytes more of main stack). If a module fails to boot, build
without the feature:

```sh
mise run build:esp32-s3-generic -- --no-default-features --features log-ring,package-installer,package-slh-dsa-sha2-128s,wasm-engine-wamr,watchdog
```

## Emulator

The image does not run to the shell in Espressif's QEMU. The emulator has no
Wi-Fi radio, and the image starts the radio. The build without `psram` boots in
QEMU as far as the Wi-Fi registration (startup, LittleFS format, random
generator). With `psram`, QEMU reports a PSRAM of 2 MiB that it does not map,
and the firmware stops with an address error at the first access. The
[`esp32-s3-qemu`](../esp32-s3-qemu) board stays the emulator test of the shared
firmware.
