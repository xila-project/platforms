# Arduino Nano 33 BLE example

Xila on the Arduino Nano 33 BLE (nRF52840): a headless system behind the USB
serial port, with its root file system in the internal flash. No display, no
network, no external storage.

```sh
mise run flash:nano-33-ble
```

builds the firmware and writes it through the Arduino bootloader, which stays
in place. Then open the serial port the board presents (any speed), for example
`picocom /dev/ttyACM0`, and log in as `administrator`. The account has no
password yet: press Enter at the password prompt, then type a new password and
its confirmation. The session starts after the password is set.

On first start, the firmware formats the LittleFS partition and creates the
default account. The default flash task writes the firmware only and keeps the
file system. To replace the file system with a blank image, run
`mise run flash:nano-33-ble-erase-storage`. This deletes all files.

## Layout

| Region | Flash | Use |
|---|---|---|
| Bootloader | `0x00000`-`0x10000` (64 KiB) | Arduino's, never written |
| Firmware | `0x10000`-`0x80000` (448 KiB) | Xila |
| File system | `0x80000`-`0x100000` (512 KiB) | LittleFS, 4 KiB blocks |

The `layout.toml` file holds these addresses. The build script generates the linker script and layout constants from it. The RAM is 256 KiB.
It holds static data, the heap, and a 32 KiB stack. When `crash-report` is
enabled, the last 256 bytes hold the crash record and the stack starts below it.

## Linked C programs

Build with `native-linked` to mount `c_demo` and `hexdump` under
`/applications/executables`. Install Python 3.12 or later, Clang, LLVM, LLD,
Zstandard, and Arm bare-metal GCC.

```sh
export XILA_SDK_DIRECTORY="$(mise run --quiet setup:native-sdk thumbv7em-none-eabihf)"
mise run build:nano-33-ble -- --features native-linked
```

After login, `hexdump /file.txt` reads `file.txt` in your home directory.
With `native-linked`, the firmware has 576 KiB and LittleFS starts at
`0xA0000` with 384 KiB.

`native-linked` and `native-dev` place LittleFS at `0xA0000`. The default build
places it at `0x80000`. Back up your files before you switch between them. The
firmware does not migrate files. If it cannot mount LittleFS at the configured
address, it formats the partition and creates the default account.

## Recovery

- Opening the port at 1200 baud and closing it reboots into the bootloader
  (`stty -F /dev/ttyACM0 1200 hupcl`). The nanoflash task performs this touch and waits for the bootloader.
- nanoflash 0.1.1 can connect before the bootloader is ready after the 1200 baud
  reset. If it reports `Protocol error while connecting`, run the same task a
  second time.
- A panic or fault resets the board. After three consecutive crashes, the
  board stays in the bootloader.
- Double-tapping the reset button always enters the bootloader.

Build with `--features crash-report` to save the panic or fault message across
a reset. The next start logs it once. This feature is off by default.

Build with `--features bring-up` when the console itself is in doubt: the start
then waits for a terminal before doing anything that can fail, and the board
returns to its bootloader if none opened the port within a minute.

## GPIO Devices

Header pins and onboard LEDs are exposed as character devices under `/devices/gpio/`:

- Header digital pins: `/devices/gpio/d0` .. `/devices/gpio/d13`
- Header analog pins: `/devices/gpio/a0` .. `/devices/gpio/a7`
- Onboard LEDs:
  - `/devices/gpio/d13` (yellow `LED_BUILTIN`, P0.13, active-high, initially off)
  - `/devices/gpio/led_red` (P0.24, active-low, initially off)
  - `/devices/gpio/led_green` (P0.16, active-low, initially off)
  - `/devices/gpio/led_blue` (P0.06, active-low, initially off)

### Shell Usage

Read pin level (returns the text `0` or `1` followed by a newline):
```sh
cat /devices/gpio/d13
```

Write output level:
```sh
# Turn on yellow LED_BUILTIN (P0.13, active-high):
echo 1 > /devices/gpio/d13
# Turn off yellow LED_BUILTIN:
echo 0 > /devices/gpio/d13

# Turn on RGB red LED (P0.24, active-low):
echo 0 > /devices/gpio/led_red
# Turn off RGB red LED:
echo 1 > /devices/gpio/led_red
```

A write holds a single `0` or `1` (ASCII or raw byte), optionally surrounded by whitespace; anything else is rejected with `Invalid parameter`.
Pins can also be dynamically configured via VFS control commands (kind `b'g'`: `CONFIGURE` `0x00`, `RELEASE` `0x01`, `GET_CAPABILITIES` `0x02`).
Power-enable lines (P0.22 sensor rail, P1.00 I2C pullup, P0.17 PDM power, P1.09 power LED) and internal sensor buses remain reserved.

## Restart

`reboot` (administrator or root) stops the shell, commits and unmounts the
LittleFS partition, then resets the board through the power device
`/devices/power`. The board cannot power itself off or sleep yet: `poweroff`
reports that the action is unsupported.

## Limits

- The date starts from the build date at every power-up: the board has no clock
  that keeps running without power.
- The USB identifiers are the test pair of pid.codes (`1209:0001`).
- Input goes through a line discipline (echo, backspace, line buffering).

## Design decisions

Design decisions that concern this crate:

- [0005.  Board portfolio: a small, deeply qualified reference set](../../documentation/decisions/0005-board-portfolio.md)
- [0006.  Repository layout: one driver crate per backend family](../../documentation/decisions/0006-repository-layout.md)
- [0010.  CI installs native packages through mise; host tests use nextest](../../documentation/decisions/0010-ci-packages-and-nextest.md)
- [0013.  CI and releases run only locked or tagged revisions](../../documentation/decisions/0013-locked-revisions-in-ci.md)
- [0015.  Nano 33 BLE flash and RAM layout behind the Arduino bootloader](../../documentation/decisions/0015-nano-33-ble-memory-layout.md)
- [0016.  Device nodes and boot executables in memory, not in flash](../../documentation/decisions/0016-devices-in-memory.md)
- [0032.  Time sources per platform: build date, time zone, network time, real-time clock](../../documentation/decisions/0032-time-sources.md)
- [0035.  mold linker for host Linux builds](../../documentation/decisions/0035-mold-linker.md)
- [0038. Make the Nano 33 BLE crash report optional](../../documentation/decisions/0038-nano-crash-report-feature.md)
- [0040. Task and executor activity metrics in native and embedded examples](../../documentation/decisions/0040-executor-activity-metrics.md)

## Flashing with nanoflash

The board layout and manifest are in this directory. Build the firmware, set
`FLASH_PORT`, then run `mise run flash:nano-33-ble`. The task calls nanoflash and
writes the firmware only. To delete all files, run
`mise run flash:nano-33-ble-erase-storage`. Do not run either task without a
board connected.
