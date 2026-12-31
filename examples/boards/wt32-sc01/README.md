# WT32-SC01

Wireless-Tag's WT32-SC01: an ESP32 on the ESP32-WROVER-B module, with 4 MB of
flash and 8 MB of PSRAM, and a 3.5-inch 480 × 320 touch screen. The build and
flash steps, the display pins and the memory notes are in the
[board README](../README.md#build-and-flash-the-wt32-sc01-firmware).

The default firmware leaves the `network-settings` feature off. The Settings
application omits the Network tab. The Wi-Fi-only check enables it together
with the firmware Wi-Fi feature.

## Packaged services

The optional `services` feature starts [packaged services](../../../firmware/espressif/README.md#packaged-services)
before login, each package with its own user. It is off by default.
Wi-Fi is off by default on this board and does not link with the WebAssembly
engines. A service that uses the network must be a built-in or native program.

## Release files

The release files include the console file transfer (`console_management`,
[decision 0088](../../../documentation/decisions/0088-console-file-transfer-in-releases-without-a-network-path.md)).
The image has no Wi-Fi and mounts no microSD card, so this is the way to give
the board a package. See
[package installation](../README.md#install-a-package-without-a-network).

With the feature, the application image is 2,045,296 bytes (62.4 % of the
firmware partition) and static RAM is 108,812 bytes. A build without the feature
is 48,880 bytes smaller and uses the same static RAM. Measured with
`release-embedded` on 2026-12-23. The transfer has not run on this board.

## WAMR interpreter in instruction RAM

The WT32-SC01 firmware build places WAMR's classic bytecode interpreter
function (`wasm_interp_call_func_bytecode`) and its Xtensa literal pool in
instruction RAM (IRAM). This keeps the interpreter's instruction fetches off
the flash cache that PSRAM accesses share. A Wasmi build has no matching
function or literal pool.

The firmware build compiles WAMR with Espressif Clang. In this build, the
placement uses 21,400 additional bytes of IRAM and leaves 92,440 bytes in the
linker IRAM region. The flash application image grows by 144 bytes. The heap
cost is zero. The build script checks after the link that the function is in
IRAM.

Measurement images with the same placement (issue 425): warm Calculator
evaluations took 31% fewer CPU cycles with GCC and 39% fewer with Clang. The
GCC image used 18,048 additional bytes of IRAM.

ESP32-S3 boards omit this placement because their instruction and data regions
share internal SRAM, so it would take heap. Measure it on an ESP32-S3 before
enabling it there.

See [Applications issue 425](https://github.com/xila-project/applications/issues/425)
for the board comparison.

## GPIO

The firmware mounts devices on the free pins of the expansion
connectors. For GPIO devices, `/devices/gpio/pin<number>` uses the GPIO number
of the ESP32. The pin table is `src/firmware/gpio.rs`. The tracking issue is
[platforms#221](https://github.com/xila-project/platforms/issues/221), and the
control commands are in Core's `devices/src/gpio.rs`
([core#384](https://github.com/xila-project/core/issues/384)).

Source: Wireless-Tag WT32-SC01 datasheet V1.0, page 7, figure 4 "Interface
Definition Diagram". The board has two 2 × 20 expansion connectors (items 8 and
9 of the datasheet). They are wired pin to pin, so a pin has the same signal on
both connectors.

| Device | Connector signal | Note |
|---|---|---|
| `/devices/gpio/pin2` | IO2 | Strapping pin |
| `/devices/gpio/pin4` | IO4 | |
| `/devices/gpio/pin5` | IO5 (I2S_SCLK) | Strapping pin |
| `/devices/gpio/pin12` | IO12 | Strapping pin |
| `/devices/gpio/pin25` | IO25 (I2S_LRCK) | |
| `/devices/gpio/pin26` | IO26 (I2S_DSDIN) | |
| `/devices/gpio/pin27` | IO27 | |
| `/devices/gpio/pin32` | IO32 | |
| `/devices/pwm/main` | IO33 | |
| `/devices/gpio/pin34` | IO34 | Input only |
| `/devices/gpio/pin35` | IO35 (I2S_ASDOUT) | Input only |
| `/devices/gpio/pin36` | SENSOR_VP | Input only |

## DAC output

Enable the board's `dac` feature to mount `/devices/dac/main`. It uses DAC1
on IO25 (GPIO 25). The feature is off by default. It reserves GPIO25 and
removes that pin from the GPIO devices. Do not combine `dac` with `can`, which
uses GPIO25 and GPIO26.

Write a little-endian `u16` raw code to set the output. The code range is
0 through 255. Use the `GET_INFO` control command to read the resolution and
the `DISABLE` command to turn off the output. After `DISABLE`, the pad is high
impedance. The next write turns the output on again.

The chip samples the strapping pins at reset. At reset, the firmware does not
run and the pins have their internal pull resistors only, so only an external
circuit can change the sampled level:

- GPIO 12 (MTDI) selects the voltage of the flash and PSRAM supply. The flash
  and PSRAM of the ESP32-WROVER-B use 3.3 V. If an external circuit holds GPIO
  12 high at reset, the chip selects 1.8 V and the board does not boot. Keep
  GPIO 12 low or floating at reset (it has an internal pull-down).
- GPIO 2 must be low or floating when GPIO 0 is low at reset, or the chip
  cannot enter the download mode. It has no effect on a normal boot.
- GPIO 5 sets, with GPIO 15, the timing of the SDIO slave. The firmware does
  not use the SDIO slave.

The input-only pins have no output driver and no pull resistor.

### Withheld pins

The firmware creates a device for no other pin. The `CONFIGURE` command of a
device reconfigures its pin, so the firmware withholds every pin that the board uses, even when the
figure shows it on a connector:

| GPIO | Connector signal | Reason |
|---|---|---|
| 0 | IO0 (I2S_MCLK) | The USB-UART bridge drives it, with EN, to enter the boot loader. |
| 1 | TXD | UART0 transmit: the console. GPIO 3 (receive) is not on the connector. |
| 13, 14, 15 | IO13, IO14, IO15 | Display on HSPI: data, clock, chip select. |
| 21, 22, 23 | IO21, IO22, IO23 | Display command or data, reset and backlight. |
| 18, 19 | I2C_SDA, I2C_SCL | Touch panel I2C. |
| 39 | SENSOR_VN | The touch controller drives its interrupt line. The firmware polls instead. |
| 6 to 11, 16, 17 | | Flash and PSRAM of the module (not on the connectors). |

The display and touch pins come from the [board README](../README.md#build-and-flash-the-wt32-sc01-firmware)
and `src/firmware/screen.rs`. The figure does not give GPIO numbers for
I2C_SDA and I2C_SCL: they are the touch panel pins 18 and 19.

### Use

The command-line shell has no command that sends GPIO control commands. Check
the devices with:

```
ls /devices/gpio
```

The output lists the GPIO devices for the current firmware features. Applications use the
`CONFIGURE`, `RELEASE` and `GET_CAPABILITIES` control commands of kind `b'g'` on
`/devices/gpio/pin<number>`, and then read or write one byte (`0` or `1`). A read
or write fails with `DeviceUnavailable` until `CONFIGURE` configures the line.
`RELEASE` returns the pin to high impedance. Closing the device does not release
the pin: the pin keeps its configuration, and an output keeps its level, until
an application sends `RELEASE` or `CONFIGURE` again. Release on close is tracked
in [core#384](https://github.com/xila-project/core/issues/384).

Hardware validation is open: see the status in platforms#221.

## Design decisions

- [0036.  Board crates declare the exposed and withheld GPIO pins](../../../documentation/decisions/0036-board-gpio-exposed-and-withheld-pins.md)
Design decisions that concern this crate:

- [0005.  Board portfolio: a small, deeply qualified reference set](../../../documentation/decisions/0005-board-portfolio.md)
- [0006.  Repository layout: one driver crate per backend family](../../../documentation/decisions/0006-repository-layout.md)
- [0010.  CI installs native packages through mise; host tests use nextest](../../../documentation/decisions/0010-ci-packages-and-nextest.md)
- [0013.  CI and releases run only locked or tagged revisions](../../../documentation/decisions/0013-locked-revisions-in-ci.md)
- [0023.  One shared Espressif firmware crate and one crate per board](../../../documentation/decisions/0023-espressif-board-layout.md)
- [0029.  No compare-and-set on PSRAM on Xtensa; cache erratum flags on ESP32](../../../documentation/decisions/0029-xtensa-psram-atomics.md)
- 0034. Wasm memory growth allowance is set per board (superseded by 0043; see the index)
- [0035.  mold linker for host Linux builds](../../../documentation/decisions/0035-mold-linker.md)
- [0048. Use compact software SHA-2 on Espressif targets](../../../documentation/decisions/0048-compact-sha2-on-espressif.md)
- [0050.  Remap source paths with stable compiler flags](../../../documentation/decisions/0050-stable-source-path-remapping.md)

## Flashing with nanoflash

The board layout and manifest are in this directory. Build the firmware, set `FLASH_PORT`, then run `mise run flash:wt32-sc01`. The default task writes the bootloader, partition table and firmware, and does not write the storage. A board with the earlier storage needs a new storage image ([storage format 2](../README.md#storage-at-boot)). To delete all stored files, build the storage image and run `mise run flash:wt32-sc01-erase-storage`.
