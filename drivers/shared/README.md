# Shared platform drivers

## Serial console output

The `serial-console-output` Cargo feature provides the output queue and log
handling for serial consoles. The `usb-console` and `uart-console` features
enable it. USB keeps the newest queued output while the host port is closed.
UART treats the host as connected. The logger for both transports can
overwrite old bytes with the host connected.

Espressif and STM32 enable `serial-console-output` for their own transports.
Their writers wait for space. The logger queues whole lines and drops messages
when the queue fills. During an interactive session, the log gate skips
informational messages and limits warnings and errors.

## Long poll log

The `long-poll-log` Cargo feature provides `long_polls::log_long_polls`. A
firmware runs it as a task to log the name of each task that holds its executor
for more than 5 ms in one poll. It needs the `task_metrics` feature of Core. The
module documentation gives its limitations.

## Virtual GPIO

The `virtual-gpio` Cargo feature mounts four virtual GPIO lines at
`/devices/gpio/pin0` to `/devices/gpio/pin3`. The native and browser examples
enable it by default, because these targets have no GPIO hardware. The lines
use the same GPIO device contract as a board, so a program such as Hardware
Lab runs unchanged.

- Two virtual wires connect `pin0` to `pin1` and `pin2` to `pin3`. A line
  reads the level that the other end of its wire drives.
- When nothing drives a wire, the pull resistors set the level, and a floating
  wire reads low. An open-drain output drives only the low level.
- `pin3` is an input only.

## Terminal interrupts

The module `terminal` of `xila-drivers-core` has the line discipline of a console.
Enable `terminal-interrupt` to recognize Control+C before a command reads
input. Connect the console's `TerminalInterrupt` to its `TerminalInputDevice`
with `enable_interrupts`. A receive task calls `receive`. An interrupt
handler calls `defer` and wakes the console task to call `deliver`.

Canonical input discards the cancelled line and keeps bytes after Control+C.
While a foreground command runs, a full canonical queue waits up to 200 ms for
room. If the command still does not read, the receiver drops excess bytes
to keep checking for Control+C. Each further packet waits up to 200 ms before
the drop, so a large paste delays the interrupt. A command that pauses for more
than 200 ms with a full queue loses input. Raw input keeps the
usual flow control and passes every interrupt byte to the reader.

## Capacitive touch controllers

Enable `touch-gt911` for the Goodix GT911 or `touch-ft6336` for the FocalTech
FT6336U. Both features are off by default. Both drivers implement
`devices::touch::TouchSensor` on a blocking `embedded_hal::i2c::I2c` bus.

For the GT911, complete the reset sequence on the board. The Linux driver
`goodix.c` uses these steps:

1. Hold reset low for more than 10 ms.
2. Set the interrupt pin low for `0x5D` or high for `0x14`. Wait more than 100 us.
3. Set reset high. Wait more than 5 ms.
4. Hold the interrupt pin low for 50 ms.
5. Change the interrupt pin to an input.

Pass the address
that the interrupt pin selected to `Gt911::new(i2c, address, transform)`.
Use `Gt911Address::InterruptLow` for `0x5D` or `Gt911Address::InterruptHigh`
for `0x14`. Set the width and height in `TouchTransform` to the screen
dimensions after rotation. The controller must report one coordinate unit
per pixel.

The driver accepts the product identifier `911` followed by a zero byte.
It polls the first point and keeps it until the controller reports a move
or a release. A bus failure, a proximity record or an invalid report
returns an error. No board in this repository uses the GT911 yet.
The driver is untested on hardware.

## Resistive touch controller

Enable `touch-xpt2046` for the XPT2046. The feature is off by default. The driver
implements `devices::touch::TouchSensor` on a blocking
`embedded_hal::spi::SpiDevice`. Use SPI mode 0 and a clock of at most 2 MHz. The
driver does not use the interrupt line of the controller.

A resistive panel gives voltages, not pixels, so each board needs a calibration:

1. Read the results of the X and Y axes at two opposite corners of the panel.
2. Put the smaller and the larger result of each axis in a `RawRange`.
3. Set the width and height in `TouchTransform` to the screen dimensions after
   rotation. If an axis of the controller decreases on the screen, mirror it.

The calibration is one linear scale for each axis. It does not correct a panel
that is rotated by a small angle. No function of the user interface changes the
calibration.

The driver takes the median of three samples of each axis. If the samples differ
too much, it keeps the last point. A touch starts at a higher pressure than the
pressure that keeps it. The ESP32-2432S028R uses the XPT2046. The driver is
untested on hardware.

## Design decisions

- [0094. Read one point from the Goodix GT911](../../documentation/decisions/0094-read-one-point-from-the-goodix-gt911.md)
- [0113. Read a resistive panel with an own XPT2046 driver](../../documentation/decisions/0113-read-a-resistive-panel-with-an-own-xpt2046-driver.md)
- [0104. Share the startup steps of the headless Cortex-M boards](../../documentation/decisions/0104-share-the-startup-of-the-cortex-m-boards.md)
