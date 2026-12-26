# ESP32-2432S028R (Cheap Yellow Display)

A low-cost board with an ESP32-WROOM-32 (4 MB of flash, no PSRAM) and a 2.8-inch
320 x 240 screen with a resistive touch panel.

> [!WARNING]
> No board has run this firmware yet. The pins come from documents, and the memory
> values are calculated. The board is not in the release files and not in the
> flasher of the website until a person has tested it.

| Property | Value |
|---|---|
| Console | UART0 at 115200 baud, TX GPIO1, RX GPIO3, through the CH340C USB bridge |
| Display | ILI9341 on SPI2 at 40 MHz, with two draw buffers of 12,800 bytes and DMA |
| Touch | XPT2046 on SPI3 at 2 MHz |
| Flash layout | 4 MiB: 2,560 KiB firmware at `0x10000`, 1,472 KiB LittleFS at `0x290000` |
| WebAssembly | WAMR classic and the package installer, with the limits of a board without PSRAM |
| Left out | Neural networks, Wi-Fi, the microSD slot, the speaker and the light sensor |

## Build and flash

Connect the USB port and run these commands. The second flash task also writes the
storage image, with the shortcuts of the native applications, and deletes all files
on the board. Use it for the first installation.

```sh
mise run build:esp32-2432s028r
export FLASH_PORT=/dev/serial/by-id/BOARD-NAME
mise run flash:esp32-2432s028r
mise run flash:esp32-2432s028r-erase-storage
```

The settings of the image are in [`image.sh`](image.sh).

## Board revisions

The revisions have the same pins, but not the same panel.

| Revision | Panel | Build |
|---|---|---|
| One micro USB port | ILI9341 | Default |
| One micro USB port and one USB-C port | ST7789 | `mise run build:esp32-2432s028r -- --features panel-st7789` |

A build for the wrong panel shows a mirrored image. Continuous integration does not
build `panel-st7789`.

## Memory

Without PSRAM, the graphical shell and all applications share the internal RAM. The
values are in bytes. They are calculated from the size report of the WT32-SC01 on
`main` at `909cfa6`, and from its boot log of 2026-12-08.

| Memory | WT32-SC01, internal RAM | ESP32-2432S028R |
|---|---:|---:|
| Heap reservation in the first data RAM region | 98,304 | 131,072 |
| Heap in the region that the boot loader frees | 98,768 | 98,768 |
| Heap | 197,072 | 229,840 |
| Draw buffers | 38,400 | 25,600 |
| Heap in use after the start | 66,016 | 53,216 |
| Free heap after the start | 131,056 | 176,624 |
| Main stack | 87,796 | 55,028 |

The main stack of the WT32-SC01 used 24,464 bytes at the first prompt. The linker
requires 40 KiB here. [Decision 0114](../../../documentation/decisions/0114-run-the-graphical-shell-on-a-board-without-psram.md)
gives the reasons for these values.

A WebAssembly application gets at most 64 KiB of linear memory. The graphical
applications Calculator and Digits need PSRAM, so the storage image does not have
them.

## Pins

Source: the schematic of the manufacturer, version 0.1 (July 2022), in the
[community repository](https://github.com/witnessmenow/ESP32-Cheap-Yellow-Display/tree/main/OriginalDocumentation/5-Schematic),
and its [pin list](https://github.com/witnessmenow/ESP32-Cheap-Yellow-Display/blob/main/PINS.md).

| Function | GPIO |
|---|---|
| Display | data 13, clock 14, chip select 15, command or data 2, backlight 21. The reset line is the reset of the ESP32 |
| Touch | clock 25, data in 32, data out 39, chip select 33, interrupt 36 (not used) |
| microSD slot | clock 18, data in 23, data out 19, chip select 5 |
| RGB light, active low | red 4, green 16, blue 17 |
| Speaker amplifier | 26 |
| Light sensor | 34 |
| Boot button | 0 |
| Free on the connectors | 22, 27, 35 (input-only) |

The firmware mounts `/devices/gpio/pin<number>` for the free pins and for the RGB
light. The table is in [`gpio.rs`](src/firmware/gpio.rs).

The display, the touch controller and the microSD slot each have their own wires,
and the ESP32 has two SPI controllers for them. The firmware uses both, so it does
not mount a microSD card.

## Touch calibration

A resistive panel needs a calibration. `CALIBRATION` in
[`screen.rs`](src/firmware/screen.rs) has the values of the Arduino examples for this
board. If the touch point is not under the finger, change these values and build
again.
