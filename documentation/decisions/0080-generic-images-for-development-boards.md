# 0080. One generic headless image for each Espressif development board family

- Status: Accepted
- Date: 2026-12-20
- Source: Recorded (https://github.com/xila-project/platforms/issues/448)
- Crates: `xila-board-esp32-generic, xila-board-esp32-s3-generic, xila-board-esp32-c3-generic, xila-board-esp32-c6-generic`
- Review trigger: a development board needs pins or peripherals that the image cannot detect, the flasher selects an image by flash size, or esp-hal reports the PSRAM reliably on the ESP32-S3

## Context

Most people who want to try Xila have a plain development board with an
ESP32, ESP32-S3, ESP32-C3 or ESP32-C6 chip and no display. The release files
and the website flasher covered only the WT32-SC01, the WT32-SC01 Plus and
the Arduino Nano 33 BLE. Decision 0023 stated that no generic hardware build
remained, and decision 0005 kept the board set small.

## Decision

Platforms builds one generic image for each of the four chips. The board
crates are `esp32-generic`, `esp32-s3-generic`, `esp32-c3-generic` and
`esp32-c6-generic`. The maintainer chose this option on 2026-12-20
(platforms#448). The name follows the chip, with the suffix `-generic`, because
the image does not depend on a board.

- **Console.** Every generic image uses UART0 at 115200 baud on the default
  pins of the chip. This is the default console of ESP-IDF on these chips. It
  is also the UART port of the ESP32-DevKitC, the ESP32-S3-DevKitC-1, the
  ESP32-C3-DevKitM-1 and the ESP32-C6-DevKitC-1, which have a USB-to-UART
  bridge. A board that has only a native USB port, such as a board without a
  bridge, shows no console. A console on the USB Serial/JTAG controller or on
  both ports is a follow-up (platforms#599).
- **Features.** An image enables only the features that need no board wiring:
  the console shell, the file system, the WebAssembly runtime with the package
  installer where the chip can run it, and Wi-Fi where the repository supports
  it for the chip. Each feature is a Cargo feature of the board crate.
- **Entropy.** The image reserves the random number generator and ADC1 for
  the analog entropy source, like the hardware boards. The first login
  creates the first account.
- **Flash layout.** Each chip has one 4 MiB layout. A board with more flash
  works: nanoflash accepts a flash larger than the layout, and Xila leaves the
  rest unused. 8 MiB and 16 MiB layouts need a storage partition that
  follows the detected flash size, and the firmware reads the storage
  partition at build time (platforms#600).
- **Memory.** The image uses the internal memory only. The ESP32-S3 has an
  opt-in `psram` feature that lets esp-hal detect quad or octal PSRAM and its
  size at run time, at 40 MHz. It is off in the default and in the release
  image: the automatic mode of esp-hal 1.3.0 leaves the flash controller in a
  slow mode and changes SPI1 when a module has no PSRAM, and its quad
  detection accepts any identifier except 0xFFFFFF. A hardware test of three
  modules must pass before the feature is on by default
  ([platforms#606](https://github.com/xila-project/platforms/issues/606)).
  The ESP32 leaves its PSRAM unused: it needs compiler workarounds for it,
  which cost flash on every module.
- **Flash type.** The image uses dual I/O flash. Modules with octal flash, for
  example the ESP32-S3-WROOM-2, are not supported.
- **Release files.** The release bundle names each image with its board
  identifier. The website selects it from the chip. The development release
  workflow builds the four boards. The storage image comes from the `headless`
  profile of `tools/fs_image`, which seeds the official registry and the time
  zone and installs no application. The release firmware has the default
  features of the board. The ESP32, ESP32-S3 and ESP32-C6 releases also
  have the console file transfer (decision 0088). The flash header of every
  image is DIO, 4 MiB and 40 MHz. `package_board.py` checks it.

## Impact on the design priorities

RAM and flash memory: each image carries only the features that it needs. A
board crate adds no code to the other boards. Maintainability: four small
crates replace one crate for each named board, and the shared firmware stays
unchanged. Security and stability: the same entropy source and the same
watchdog as the hardware boards. CPU time: none.

## Measured sizes

`release-embedded`, esp-hal 1.3.0. The ESP32-S3 row dates from 2026-12-21 (default features, no PSRAM). The other rows date from 2026-12-20 on Platforms `d4973f0e`.

| Image | Features | Image (bytes) | Partition | Static RAM (bytes) |
|---|---|---:|---:|---:|
| `esp32-s3-generic` | WAMR, package installer, Wi-Fi | 1,823,456 | 3,145,728 (58.0 %) | 233,372 |
| `esp32-generic` | WAMR, package installer | 1,233,104 | 2,097,152 (58.8 %) | 107,152 |
| `esp32-c3-generic` | Wi-Fi, no WebAssembly | 1,300,432 | 2,097,152 (62.0 %) | 263,652 |
| `esp32-c6-generic` | Wasmi, package installer, SLH-DSA signatures | 1,632,144 | 2,621,440 (62.3 %) | 288,680 |

## Alternatives that were rejected

- One image for each named board (option 2 of platforms#448). It gives
  more precise pin defaults at the cost of more images to build and test. A
  named board stays possible when it needs pins that the generic image cannot
  detect.
- Keep only the current boards. Most visitors with a development board could
  not flash Xila from the website.

## Consequences

The ESP32-C3 image replaces the `esp32-c3-devkitm-1` board crate. Both were
the same image on the same layout, so a flashed board keeps its files. The old
name and its build and flash tasks are gone (before 1.0, platforms#448).
Decision 0023 no longer states that no generic hardware build remains.
Decision 0005 keeps its reference set for validation: the generic images are
build-only until a person runs them on a board of each chip.

## References

- https://github.com/xila-project/platforms/issues/448.
- `examples/boards/README.md`.
