# Arduino Nano 33 BLE example

Xila on the Arduino Nano 33 BLE (nRF52840): a headless system behind the USB
serial port, with its root file system in the internal flash. No display, no
network, no external storage.

```sh
mise run flash:nano-33-ble
```

builds the firmware and writes it through the Arduino bootloader, which stays
in place. Then open the serial port the board presents (any speed), for example
`picocom /dev/ttyACM0`. On a fresh file system, choose a user name and enter and
confirm a password. On an existing file system, use your saved credentials.

On first start, the firmware formats a blank LittleFS partition. The shell creates
the first account when you sign in. The default flash task writes the firmware
only and keeps the file system. To replace the file system with a blank image, run
`mise run flash:nano-33-ble-erase-storage`. This deletes all files.

## Storage at boot

The firmware formats the file system region only when it is blank: the mount
finds no valid LittleFS metadata, and neither of the first two blocks holds the
superblock magic (`littlefs` at byte 8). An erased region is blank. In every
other case, for example after a read error or with a volume of another size,
the firmware does not write the region. The boot stops, and the console repeats
this message every 10 seconds:

```text
Cannot mount the storage (...). The boot stops. Only blank storage is formatted; erase it to format it
```

The USB console stays active, so the flash tasks and the 1200 baud touch still
work. To delete the files and format the region, run
`mise run flash:nano-33-ble-erase-storage`. The repository has no task that
copies the region from the board to the computer.

## Watchdog

The `watchdog` feature is off by default. Opening and closing the USB serial
port at 1200 baud uses a software reset to enter the Arduino bootloader.
The nRF52840 watchdog keeps running across this reset, and the bootloader
does not feed it. With executor supervision active before the touch, the
watchdog can reset the board about 22.5 to 30 seconds later, during a
firmware write.

Build with `--features watchdog` to test the 30-second watchdog. Read
`/devices/watchdog` to check its status. The watchdog pauses during a debug
halt. See [Platforms #363](https://github.com/xila-project/platforms/issues/363)
for bootloader-safe supervision.

## Layout

| Region | Flash | Use |
|---|---|---|
| Bootloader | `0x00000`-`0x10000` (64 KiB) | Arduino's, never written |
| Firmware | `0x10000`-`0x80000` (448 KiB) | Xila |
| File system | `0x80000`-`0x100000` (512 KiB) | LittleFS, 4 KiB blocks |

The `layout.toml` file holds these addresses. The build script generates the linker script and layout constants from it. The RAM is 256 KiB.
It holds static data, the heap, and a 32 KiB stack. When `crash-report` is
enabled, the last 256 bytes hold the crash record and the stack starts below it.

## Main stack

The firmware logs `Xila: main stack high-water N of 32768 bytes (estimate)`
before each shell starts. The value is the deepest use of the main stack since
the start. Run your commands, then type `exit` to see the current value. A value
equal to the size of the stack means that the stack reached the heap.

The `main-stack-report` feature gates this measurement. It is on by default.
To leave it out, build with `--no-default-features` and the other default
features.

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
firmware does not migrate files. If the configured address holds no LittleFS
superblock, it formats the partition and writes the seed marker, so the first
login can create an account. If it holds a superblock that does not match, the
boot stops (see [Storage at boot](#storage-at-boot)).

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

## Header peripherals

| Device | Controller | Header pins |
|---|---|---|
| `/devices/i2c/i2c0` | TWIM0 | A4 data, A5 clock |
| `/devices/spi/spi2.0` | SPIM2 | D10 active-low select, D11 output, D12 input, D13 clock |
| `/devices/uart/uart1` | UARTE1 | D0 transmit, D1 receive |
| `/devices/adc/a0` | SAADC, channel 0 | A0 |
| `/devices/pwm/d5` | PWM0, channel 0 | D5 |

SPIM2 has its own hardware instance. TWIM0 shares an instance with SPIM0,
and TWIM1 shares an instance with SPIM1. The USB controller serves the
console and logger. UARTE1 uses TIMER2 and two peripheral interconnect
channels for continuous reception.

- **I2C:** Use external pull-ups on A4 and A5. The bus uses seven-bit addresses
  and starts at 100 kHz. It supports 100, 250, and 390 kHz. The 390 kHz setting
  uses the timing specified by Nordic anomaly 219. The controller rejects
  other frequencies. A transaction can contain several read and write
  segments. Adjacent segments in the same direction share an address phase.
  A change in direction sends a repeated START. The longest read run and
  the longest write run must fit together in the 128-byte DMA buffer.
  The same limit applies to writes from flash and RAM. A `TRANSACTION` with
  one empty write probes the selected address through GPIO at Standard-mode
  speed. It sends no data bytes. An address that does not respond returns
  `NotFound`. The driver returns `Unsupported` for any other zero-length
  read or write.

  A transfer that stalls returns a timeout. If the controller still waits
  for STOP, requests return a timeout until the target releases the clock.
  Before the next transfer, the driver can clear a stuck data line with up
  to nine clock pulses. See [#526](https://github.com/xila-project/platforms/issues/526)
  for recovery when the peripheral never reports STOPPED.
- **SPI:** The controller uses 8-bit words and starts at 1 MHz. It rounds
  requested frequencies from 125 kHz to 8 MHz down to a supported clock.
  D13 also drives the yellow onboard LED, which follows the SPI clock.
- **UART:** The default is 115200 baud, eight data bits, one stop bit, no parity,
  and no flow control. Baud rates come from the UARTE hardware table.
  Reads and writes on the device node are nonblocking. The receive ring
  holds 128 bytes and the transmit ring holds 64 bytes. The transmit
  discard command returns an I/O error while bytes are pending.
- **ADC:** The converter runs hardware offset calibration at startup.
  A read returns one unsigned 12-bit sample in two little-endian bytes.
  The nominal full-scale voltage for conversion is 3600 mV.
- **PWM:** The output starts at 1 kHz and 0% duty cycle. The duty scale is
  0 through 65535. Frequency requests from 4 Hz through 1 MHz are rounded
  to a period the hardware counter can generate.

## GPIO devices

The `gpio` feature is off by default, because no program of the default
firmware can configure a line and the shell has no GPIO command. Build with
`mise run build:nano-33-ble -- --features gpio` to add the nodes. Without the
feature, the firmware has no `/devices/gpio` directory and does not drive the
RGB LEDs.

Header pins reserved for peripherals do not have GPIO nodes. Other header
pins are available as `/devices/gpio/d2` through `d4`, `d6` through `d9`,
`a1` through `a3`, and `a6` through `a7`. The three RGB LEDs are mounted
as `led_red`, `led_green`, and `led_blue` in the same directory. They are
active-low and are off after the start.

The nodes are Core's GPIO line nodes. A program opens a node and sends the
control command `CONFIGURE` (kind `b'g'`, number `0x00`) before it reads or
writes. A read returns one byte, `0` or `1`. A write to an output takes one
byte, `0` or `1`. These bytes are binary values, not ASCII digits. The line
returns to high impedance when the program closes the node. Thus `cat` and
`echo` cannot read or set a line. Internal sensor buses and power-enable pins
are reserved.

## Restart

`reboot` (root or a member of the `sudo` group) stops the shell, commits and unmounts the
LittleFS partition, then resets the board through the power device
`/devices/power`. The board cannot power itself off or sleep yet: `poweroff`
reports that the action is unsupported.

## Limits

- The date starts from the build date at every power-up: the board has no clock
  that keeps running without power.
- The USB identifiers are the test pair of pid.codes (`1209:0001`).
- Input goes through a line discipline (echo, backspace, line buffering).

## 1-Wire

Build with `mise run build:nano-33-ble -- --features one_wire` to mount
`/devices/one_wire/one_wire0`. The feature assigns UARTE0 to the bus and
reserves D2 for receive and D3 for open-drain transmit. UARTE1 continues to
serve the header UART and USB serves the console.

Connect D2, D3 and the sensor data line together. Connect a 4.7 kOhm resistor
between data and 3.3 V. Connect the sensor power to 3.3 V and use a common
ground. Use external sensor power for devices that need a strong pull-up.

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
- [0047. Measure the main stack high-water mark at run time](../../documentation/decisions/0047-main-stack-measurement.md)
- [0042. Use a hardware watchdog on each embedded board](../../documentation/decisions/0042-watchdogs-on-embedded-boards.md)
- [0050.  Remap source paths with stable compiler flags](../../documentation/decisions/0050-stable-source-path-remapping.md)

## Flashing with nanoflash

The board layout and manifest are in this directory. Build the firmware, set
`FLASH_PORT`, then run `mise run flash:nano-33-ble`. The task calls nanoflash and
writes the firmware only. To delete all files, run
`mise run flash:nano-33-ble-erase-storage`. Do not run either task without a
board connected.
