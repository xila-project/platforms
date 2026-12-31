# Raspberry Pi Pico 2 W

Xila on the Raspberry Pi Pico 2 W (RP2350A, two Cortex-M33 cores at 150 MHz,
520 KiB of SRAM, 4 MiB of QSPI flash): a headless system behind the USB serial
port, with its root file system in the flash. No display, no network and no
external storage yet. Tracking issue:
[platforms#456](https://github.com/xila-project/platforms/issues/456).

> **Status:** build-only. No Pico 2 W has started this firmware yet, and no
> emulator boots the RP2350 (see the tracking issue). The steps below are the
> plan for the first start.

## Build

```sh
mise run release:raspberry-pi-pico-2-w-image
```

builds the firmware and writes two files:

| File | Use |
|---|---|
| `target/release-artifacts/raspberry-pi-pico-2-w.uf2` | Copy to the USB drive of the boot ROM |
| `target/release-artifacts/raspberry-pi-pico-2-w.bin` | Raw image of the firmware partition, from `0x10000000` |

The ELF file, for debug probes, is
`target/thumbv8m.main-none-eabihf/release-embedded/raspberry_pi_pico_2_w`
(or under `CARGO_TARGET_DIR`).

## Flash

Use one of these three methods.

### nanoflash over USB (PICOBOOT)

1. Enter the USB boot mode of the boot ROM (see below).
2. Run:

```sh
mise run flash:raspberry-pi-pico-2-w
```

The task builds the firmware, writes it, reads the flash back to verify it, and
starts it. It does not write the file system. The board manifest is
[`manifest.toml`](manifest.toml). `nanoflash run` cannot be the runner of
`cargo run` here: it refuses an RP2350 board, because the boot ROM has no
serial port. No board test records this method yet.

On Linux, a normal user needs a udev rule for the device `2e8a:000f`: see
[Flash an RP2350 board](https://alixanneraud.github.io/nanoflash/how-to/flash-an-rp2350-board.html).

### USB drive of the boot ROM (no tools)

1. Hold the BOOTSEL button.
2. Connect the board to the computer with USB. Release the button.
3. The board appears as a USB drive named `RP2350`.
4. Copy `raspberry-pi-pico-2-w.uf2` to the drive.

The boot ROM writes the file, then starts the firmware. The drive disappears.

When Xila runs with the USB console (the default), you can enter the boot ROM
without the button. Open and close the serial port at 1,200 baud (the
"1200 bps touch"):

```sh
stty -F /dev/ttyACM0 1200   # Linux; on macOS: stty -f /dev/cu.usbmodem* 1200
```

With `uart-console`, the board has no USB device and no 1200 bps touch: use
the BOOTSEL button.

### Debug probe

With a Raspberry Pi Debug Probe or another CMSIS-DAP probe on the SWD pins of
the board (SWCLK, GND, SWDIO), run:

```sh
probe-rs download --chip RP235x \
  target/thumbv8m.main-none-eabihf/release-embedded/raspberry_pi_pico_2_w
probe-rs reset --chip RP235x
```

Or build, write and start the firmware in one command, with the
`probe-rs run` runner of `.cargo/config.toml`:

```sh
cargo run -p xila-board-raspberry-pi-pico-2-w --target thumbv8m.main-none-eabihf \
  --profile release-embedded
```

## First start

1. Open the serial port that the board presents (any speed), for example
   `picocom /dev/ttyACM0`. The USB device has the test identifiers of
   pid.codes (`1209:0001`). Its serial number is the chip identifier. With
   `uart-console`, the board presents no USB device: open the serial adapter
   on GP0 and GP1 at 115,200 baud instead (see [Features](#features)).
2. On the first start, the firmware formats the LittleFS partition, if it is
   blank (see [Storage at boot](#storage-at-boot)). Choose a user name, then
   enter and confirm a password.
3. On later starts, use your saved credentials.

The log of the start goes to the same port. A host that opens the USB port
late sees the last 1,024 bytes of it. The UART has no host to wait for: the
log goes out as the firmware writes it.

## Storage at boot

The firmware formats the LittleFS partition only when it is blank: the mount
finds no valid LittleFS metadata, and neither of the first two blocks holds the
LittleFS superblock magic. In every other case the firmware does not format the
partition. The mount can still compact a long directory log (Core decision
0477). The boot then stops, and the console repeats this message every 10
seconds:

```text
Cannot mount the storage (...). The boot stops and does not change the storage. A different firmware version wrote it, or it is damaged. To keep its data, write only the firmware that wrote it, as an update. A full installation or an erase deletes all its data
```

After a read error, the message tells you to keep the storage: its data can be
intact.

To keep the files, flash the firmware version that wrote them again.

To continue without them, [erase the file system](#erase-the-file-system). The 1,200 baud
touch still works when the boot is stopped. The rule is in
[0055](../../../documentation/decisions/0055-format-only-blank-storage.md).

## Erase the file system

This deletes all files. To save a copy of the file system first, run this with
the board in the USB boot mode. The command starts the firmware at the end, so
enter the USB boot mode again after it:

```sh
nanoflash read --board examples/boards/raspberry-pi-pico-2-w/manifest.toml \
  --partition storage --output storage.img
```

Then, with the board in the USB boot mode:

```sh
mise run flash:raspberry-pi-pico-2-w-erase-storage
```

The task also writes the firmware. The next start formats the partition again,
also after a change of its size. A full chip erase
(`probe-rs erase --chip RP235x`) also removes the firmware.

## Crashes

A panic, a hard fault or an unexpected interrupt resets the board through the
watchdog. After three crashes in a row, the board enters the USB boot mode
instead, so that a firmware that cannot stay up is easy to replace. A start
that reaches the shell resets the count. The count is in watchdog scratch
register 0, which a reset keeps and a power cycle clears. Register 1 marks a
running watchdog, so that the firmware tells a watchdog timeout from a reboot
of the boot ROM, which also uses the watchdog.

The stack limit register (MSPLIM) stops a stack overflow at the end of the
heap. The overflow is then a hard fault: the board resets and the crash
counts. The HardFault handler uses the main stack again from its top, so it
does not write over the heap. With `crash-report`, the message is `stack
overflow`. It gives the address only when the exception frame fitted above the
limit: 32 bytes, or 104 bytes after the use of the floating-point unit. A panic
or an unexpected interrupt removes the limit, so that its message is complete
when the stack is almost full. The message can then write over the end of the
heap before the reset.

## Features

All features are off by default. The costs were measured on 2026-12-13 against the default build (331,224-byte image, 2,452 bytes of static RAM).

| Feature | Effect | Cost |
|---|---|---|
| `uart-console` | The shell and the log on UART0 instead of USB: GP0 (pin 1) transmits, GP1 (pin 2) receives, 115,200 baud, 8N1. The Raspberry Pi Debug Probe has a UART port for these pins. | 9,168 bytes of flash and 328 bytes of static RAM less: no USB stack |
| `watchdog` | Hardware watchdog with an 8 s timeout, fed while the executor makes progress. `/devices/watchdog` shows its status. The RP2350 counter holds at most 16.7 s. | 3,484 bytes of flash, 56 bytes of static RAM |
| `crash-report` | The message of a panic or fault stays in RAM across the reset and appears in the log of the next start. | 49,504 bytes of flash (the panic messages and their formatting), 256 bytes of RAM |

Build with features:

```sh
mise run build:raspberry-pi-pico-2-w -- --features watchdog,crash-report
```

## Layout

| Region | Address | Use |
|---|---|---|
| Firmware | `0x10000000`-`0x10200000` (2 MiB) | Xila |
| File system | `0x10200000`-`0x10400000` (2 MiB) | LittleFS, 4 KiB blocks |

The `layout.toml` file holds these addresses. The build script generates the
linker regions and the layout constants from it. The RP2350 has no bootloader
in flash: its boot ROM starts the image whose `IMAGE_DEF` block is in the
first 4 KiB of the flash. The build script places that block after the vector
table and the link fails if it is not in the first 4 KiB.

The RAM region is the 520 KiB of SRAM (`0x20000000`-`0x20082000`). It holds
static data, the heap (485 KiB, 497,260 bytes, with the default features) and
a 32 KiB stack at the top. With `crash-report`, the
last 256 bytes hold the crash record and the stack starts below it.

## Limitations

- No Wi-Fi: the CYW43439 driver is platforms#460.
- No native or Wasm executable may run on a coroutine stack yet: the stack
  limit (MSPLIM) would fault on the first switch (platforms#483).
- No GPIO, I2C, SPI, PWM or ADC devices yet.
- The second Cortex-M33 core is not used.
- A flash erase stops interrupts for tens of milliseconds, because the flash
  cannot run code while it changes.
- Erratum RP2350-E10 affects UF2 copies when the flash holds a partition
  table from another firmware. If the board does not start Xila after a copy,
  write the firmware with
  `nanoflash flash --board examples/boards/raspberry-pi-pico-2-w/manifest.toml --erase-all`.
  This also erases the file system.
