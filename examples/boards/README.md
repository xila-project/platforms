# Boards

Each folder is one board. The Espressif boards share a firmware, which most of
this page describes. The [STM32F746G-DISCO](stm32f746g-discovery)
(STMicroelectronics) and the [Raspberry Pi Pico 2 W](raspberry-pi-pico-2-w)
have their own (see [Raspberry Pi boards](#raspberry-pi-boards)).

## Espressif boards

Each Espressif folder is one board: a small binary crate that sets up its chip, pins and
drivers, describes the board, and calls `firmware_espressif::run`. The shared
firmware in [`firmware/espressif`](../../firmware/espressif) runs Xila's task
manager, virtual file system, serial console and command-line shell over the
`drivers/espressif` runtime drivers (executor, time, serial console, memory,
random and power), backed by LittleFS in internal flash.

| Board | Chip | Flash | Console | Checked by |
|---|---|---|---|---|
| [`esp32-s3-qemu`](esp32-s3-qemu) | ESP32-S3 | 4 MB | UART0 | `mise run test:esp32-s3-qemu` (Espressif QEMU) |
| [`esp32-c3-qemu`](esp32-c3-qemu) | ESP32-C3 | 4 MB | UART0 | `mise run test:esp32-c3-qemu` (Espressif QEMU) |
| [`esp32-c3-generic`](esp32-c3-generic) | ESP32-C3 | 4 MB or more | UART0 | `mise run build:esp32-c3-generic` |
| [`esp32-generic`](esp32-generic) | ESP32 | 4 MB or more | UART0 | `mise run build:esp32-generic` |
| [`esp32-2432s028r`](esp32-2432s028r) | ESP32 | 4 MB | UART0 via CH340C | `mise run build:esp32-2432s028r`. No board has run it yet |
| [`esp32-s3-generic`](esp32-s3-generic) | ESP32-S3 | 4 MB or more | UART0 | `mise run build:esp32-s3-generic` |
| [`esp32-c6-qemu`](esp32-c6-qemu) | ESP32-C6 | 4 MB | UART0 | `mise run test:esp32-c6-qemu` (Espressif QEMU) |
| [`esp32-c6-generic`](esp32-c6-generic) | ESP32-C6 | 4 MB or more | UART0 | `mise run build:esp32-c6-generic` |
| [`esp32-p4-function-ev-board`](esp32-p4-function-ev-board) | ESP32-P4 | 16 MB | UART0 | `mise run build:esp32-p4-function-ev-board` |
| [`wt32-sc01`](wt32-sc01) | ESP32 | 4 MB | UART0 via CP210x | `mise run build:wt32-sc01` |
| [`wt32-sc01-plus`](wt32-sc01-plus) | ESP32-S3 | 16 MB | USB Serial/JTAG | `mise run build:wt32-sc01-plus` |

Each board crate:

- selects exactly one chip feature of esp-hal, `xila-drivers-espressif` and
  the bootloader crate in its own `Cargo.toml`;
- keeps its partition definition beside it. Emulator boards use a CSV file.
  The generic and WT32 boards use a nanoflash layout and board manifest.
  The shared `build_support.rs` passes the LittleFS partition to the firmware;
- provides its panic handler and its application descriptor.

`mise run build:BOARD` builds a board and copies its firmware to
`target/espressif-emulator/BOARD.elf`. Emulator builds merge a flash image
at `target/espressif-emulator/BOARD-flash.bin`. The generic board builds write
an application image at `target/espressif-emulator/BOARD-application.bin`.
To add a board, follow
[Add a board with a screen](../../documentation/add-a-board-with-a-screen.md).
The guide goes from the copy of a board folder to a pull request. It lists the
supported displays and touch controllers, the bootloader and the files of a
published image.

To compile and copy only the ELF, run
`bash tools/dev/build_espressif_image.sh ESPFLASH_VERSION RUST_VERSION ESP_GCC_VERSION BOARD elf`
from the Platforms root. Supply the version pins from `mise.toml`. The script
uses the installed compiler and skips image packaging.

## Select shared shell and graphics features

The Espressif firmware dependency enables `shell` by default. To choose
which shell functions a board includes, set `default-features = false` on
that dependency and list `shell-completion`, `shell-history`,
`shell-line-editing` or `shell-process-control` as needed. Completion and history each enable line
editing. The serial console is available with all four features off.

The `account-commands` feature of a board adds the `passwd`, `id` and `groups`
commands. The WT32-SC01 and the WT32-SC01 Plus enable it by default. On
2026-12-28 it cost 21,616 bytes of flash on the WT32-SC01, and 21,072 bytes of
flash and 96 bytes of static RAM on the WT32-SC01 Plus.

The WT32-SC01 and WT32-SC01 Plus select the full `graphics` group. A board
can replace that group in its firmware dependency with any combination of
`activity`, `file-manager`, `settings`, `terminal`, `graphical-shell`,
`boot-splash`, `wasm-graphics`, `application-failures` and `file-actions`. Keep `wasm-graphics` for WebAssembly
applications that use the display. A board with a screen, such as either WT32
board, must keep `display` if it omits every feature in the `graphics` group.
Without `graphical-shell`, a board can still start a configured application on
the display.

When you omit a native application from a WT32 build, remove its shortcut
from the seed profile based on
[`wt32-native-shortcuts.txt`](../../tools/fs_image/profiles/wt32-native-shortcuts.txt).
Check that the startup configuration refers to an application included in
the build or the seed image. See the [firmware feature list](../../firmware/espressif/README.md#shell-and-graphics-features).

`mise run check:wt32-sc01-feature-removal` checks the firmware package with the
WT32-SC01 settings and three feature selections: graphics without Terminal,
`display` alone, and `graphics` without the shell features. It runs `cargo check`
only. It does not compile the board crate, link firmware or measure sizes.

## Control+C at the console

The `terminal-interrupt` feature of a board stops the foreground command when
the serial console receives Control+C, also when the command does not read its
input. With `console_management`, it also stops a program that `xila device run`
started, and ends the transfer session. On an Espressif board whose
firmware has the `terminal` feature, it also adds a Stop button to the Terminal
application. It is on for `wt32-sc01`
and `wt32-sc01-plus`, and off on the other boards. For these, add
`--features terminal-interrupt` to the build of the board.
[Decision 0093](../../documentation/decisions/0093-interrupt-a-command-at-console-input.md)
gives the limits.

## Log ring

The `log-ring` feature of a board keeps the recent log lines in a static ring
in RAM, mounts it at `/devices/log` and adds the `log` command to the shell.
Every board enables it by default. To leave it out, set `--no-default-features`
and name the other default features of the board.

The board crate chooses the size of the ring, a power of two:

| Board | Ring size |
|---|---|
| WT32-SC01 Plus, ESP32-S3 generic, ESP32-S3 QEMU, ESP32-P4, STM32F746G-DISCO, Raspberry Pi Pico 2 W | 4 KiB |
| WT32-SC01, ESP32-2432S028R, ESP32 generic, ESP32-C3 generic, ESP32-C3 QEMU, ESP32-C6 QEMU, ESP32-C6 generic | 2 KiB |
| Arduino Nano 33 BLE | 1 KiB |

The native host targets and the browser keep 64 KiB.

On the WT32-SC01, the feature costs 14,520 bytes of flash and 2,088 bytes of
static RAM. On the Arduino Nano 33 BLE, it costs 9,808 bytes of flash and 1,060
bytes of static RAM (Rust 1.100.0, `release-embedded`).

On the serial console of an Espressif board, the limiter of an interactive
session drops information lines. `log --console-level` does not change that.
The lines stay in the ring.

## Generic development boards

A generic board crate builds one headless image for one chip. The image runs
on a plain development board that has only a serial console. It uses no board
wiring. Decision [0080](../../documentation/decisions/0080-generic-images-for-development-boards.md)
gives the reasons.

| Board crate | Chip | Console | Features without wiring |
|---|---|---|---|
| [`esp32-generic`](esp32-generic) | ESP32 | UART0, TX GPIO1, RX GPIO3 | shell, file system, WAMR, package installer, Wi-Fi (opt-in) |
| [`esp32-s3-generic`](esp32-s3-generic) | ESP32-S3 | UART0, TX GPIO43, RX GPIO44 | shell, file system, WAMR, package installer, Wi-Fi |
| [`esp32-c3-generic`](esp32-c3-generic) | ESP32-C3 | UART0, TX GPIO21, RX GPIO20 | shell, file system, Wi-Fi (no WebAssembly engine) |
| [`esp32-c6-generic`](esp32-c6-generic) | ESP32-C6 | UART0, TX GPIO16, RX GPIO17 | shell, file system, Wasmi, package installer |

Each generic board has a development release bundle (`release:<board>` task).
The bundle holds the bootloader, the firmware, a storage image without
applications, the layout, and the full install and firmware update manifests.
The ESP32, ESP32-S3 and ESP32-C6 release files include the
[console file transfer](#console-file-transfer). The ESP32-C3 release files do
not: the image has no package installer.

Every generic image has these properties:

- The console is UART0 at 115200 baud. Connect the UART port of the board, the
  one behind the USB-to-UART bridge. A native USB port shows no console and
  cannot reset the board for flashing (platforms#599).
- The partition layout is 4 MiB. A board with more flash works. Xila leaves the
  flash above 4 MiB unused (platforms#600).
- The image reserves the random number generator and ADC1 for the analog
  entropy source. The first login creates the first account.
- The ESP32-C3 has no atomic instructions. The WebAssembly engines do not
  build for it, so its image has no WebAssembly runtime and no package installer.
- The image has no application bundles. Install WebAssembly applications with
  the package installer. See
  [package installation without a network](#install-a-package-without-a-network).

To build and flash an image, connect the UART port and run these commands.
Replace `BOARD` with the name of the board crate, for example
`esp32-c3-generic`. The flash task writes the
bootloader, the partition table and the application. It keeps the storage
partition at its offset when the layout does not change. These tasks build
without the console file transfer.

```sh
mise run build:BOARD
export FLASH_PORT=/dev/serial/by-id/BOARD-NAME
mise run flash:BOARD
```

### Bootloader and partition table

The bootloader region of the generic boards ends at the partition table and has
room for a signed bootloader:

| Boards | Bootloader | Partition table | Firmware | Decision |
|---|---|---|---|---|
| ESP32-S3, ESP32-C3, ESP32-C6 | `0x0`, 64 KiB | `0x10000` | `0x20000` | [0110](../../documentation/decisions/0110-64-kib-bootloader-region-on-the-generic-boards.md) |
| ESP32 | `0x1000`, 52 KiB | `0xE000` | `0x10000` | [0116](../../documentation/decisions/0116-52-kib-bootloader-region-on-the-esp32-generic-board.md) |

Each `bootloader.bin` is built from ESP-IDF with the configuration in
`bootloader/sdkconfig.defaults`.

A board that was installed with the table at `0x8000` needs a new full
installation. `mise run flash:BOARD` does it and keeps the storage, which does
not move. Do not use a release update file on such a board: it writes only the
firmware, and the board then does not start. The ESP32 is an exception: its
firmware did not move, so the update file starts and the old table stays.

To build the bootloaders again and compare them with the committed files, run
`mise run check:espressif-bootloaders`. Name one board or more to build only
those.

### Test the bootloader layout on a board

This layout has not run on a board. Do this test with one board of each chip
before the first release. Replace `BOARD` with `esp32-generic`,
`esp32-s3-generic`, `esp32-c3-generic` or `esp32-c6-generic`, and `CHIP` with
`esp32`, `esp32s3`, `esp32c3` or `esp32c6`. The first command deletes everything
on the board.

```sh
export FLASH_PORT=/dev/serial/by-id/BOARD-NAME
mise run run:espflash -- erase-flash --chip CHIP --port "$FLASH_PORT"
mise run flash:BOARD
mise run run:espflash -- monitor --chip CHIP --port "$FLASH_PORT"
```

The test passes when all these conditions are true:

- The bootloader lists the partition table and prints
  `Loaded app from partition at offset 0x20000`, or `0x10000` on the ESP32.
- The firmware prints `Xila: LittleFS mounted`.
- The first login creates an account.
- After a reset, the account is still there.

## ADC and PWM

The hardware boards mount these endpoints on their expansion connectors.

| Board | `/devices/adc/main` | `/devices/pwm/main` |
|---|---|---|
| ESP32 generic | Reserved for entropy | Unavailable |
| ESP32-C3 generic | Reserved for entropy | Unavailable |
| ESP32-S3 generic | Reserved for entropy | Unavailable |
| ESP32-C6 generic | Reserved for entropy | Unavailable |
| ESP32-2432S028R | Reserved for entropy | Unavailable |
| WT32-SC01 | Reserved for entropy | IO33 |
| WT32-SC01 Plus | Reserved for entropy | J5 pin 4, GPIO 11 |
| ESP32-P4X-Function-EV-Board | J1 pin 13, GPIO 20, ADC1 hardware channel 4 with `analog-input` | Unavailable |

The ESP32-P4X ADC node exposes one input as logical channel 0. The board
sets 12-bit resolution and approximately 11 dB attenuation. The esp-hal basic
calibration scheme uses factory data in eFuse when available. It measures the
offset against an internal ground reference otherwise. The node returns ADC
codes. The current interface reports millivolts only for converters with a
fixed reference voltage.

Both WT32 boards reserve the SAR ADC for the secure random number generator.
ADC2 can also conflict with Wi-Fi on the ESP32, ESP32-S2 and ESP32-S3.

The PWM node uses LEDC low-speed timer 1 and channel 1, with 10-bit duty
resolution. The output starts at 1 kHz and zero duty. The frequency setting
accepts 200 Hz to 20 kHz. The display backlight uses timer 0 and channel 0.
The ESP32-P4 build uses esp-hal 1.3.0, which provides neither the LEDC nor
the MCPWM driver for that chip.

The ESP32-S3, ESP32-C3 and ESP32-C6 QEMU boards omit these devices because
their QEMU models lack the peripheral support needed by the drivers.

## Linked C programs

ESP32-S3 QEMU and ESP32-C6 QEMU build with `native-linked`. On the
WT32-SC01 Plus and ESP32-P4X-Function-EV-Board, enable `native-linked` to
mount `c_demo` and `hexdump` under `/applications/executables`.

The QEMU build tasks prepare the native SDK from the Core revision in
`Cargo.lock`. Install Python 3.12 or later and Zstandard. For ESP32-S3, put the
pinned Xtensa GCC tools on `PATH`. For ESP32-C6 and ESP32-P4, install Clang,
LLVM, LLD, and RISC-V bare-metal GCC with the target's 32-bit libraries.

Continuous integration builds the WT32-SC01 Plus firmware with `native-linked`
through `mise run check:wt32-sc01-plus-native-linked`. That task prepares the
SDK itself. The check is advisory, like the other hardware board builds.

For a hardware build, prepare the SDK and pass its directory to the build
task. For the WT32-SC01 Plus, use `xtensa-esp32s3-elf` as the SDK target.

```sh
export XILA_SDK_DIRECTORY="$(mise run --quiet setup:native-sdk riscv32imafc-unknown-none-elf)"
mise run build:esp32-p4-function-ev-board -- --features native-linked
```

After login, run `hexdump /users/NAME/file.txt` to dump `file.txt` in the home
directory of the account `NAME`. The paths of `hexdump` are the paths of the shell.

## Python scripts

The Cargo feature `python` adds the program `python SCRIPT [ARGUMENTS]`, which
runs a Python script with MicroPython. `python-full` also adds `float`, large
integers, more methods and the modules `math`, `json`, `struct`, `collections`,
`binascii` and `array`. The WT32-SC01 Plus enables `python-full` by default
([decision 0126](../../documentation/decisions/0126-put-python-in-the-images-of-the-wt32-sc01-plus.md)).
A build with `--no-default-features` has Python only if you name one of the
features. ESP32-S3 QEMU offers both features, off by default:

```sh
mise run build:esp32-s3-qemu -- --features python
```

Only root and the members of the group `sudo` can start the program. They do not need
the command `sudo`:

```sh
python /users/NAME/script.py
```

A script has the rights of the account that runs it. It can
[open files and devices](https://github.com/xila-project/applications/blob/main/executables/python/README.md#files-and-devices)
with `open` and the module `os`: it can read, change and delete each file that the
account can.

`python` also permits the installation of
[Python packages](https://github.com/xila-project/applications/blob/main/executables/package/README.md#python-packages),
in an image with the package installer. Each account can start the program of an
installed package, with its shortcut or with `python_application`:

```sh
python_application /applications/bundles/IDENTIFIER/executables/PROGRAM.py
```

`python_application` refuses each script that is not in an installed package.
Before you install a package whose program uses `exec` or `eval`, read
[Access](https://github.com/xila-project/applications/blob/main/executables/python_application/README.md#access).

On the WT32-SC01 Plus, `python` adds 135,888 bytes of flash memory and 528
bytes of static RAM, and `python-full` adds 169,776 bytes of flash memory.

While a script runs, it uses 12 KiB of internal SRAM and a heap. The heap has
128 KiB on a board with external RAM, and 32 KiB on the other boards.

An image with Wi-Fi and `python` or native programs runs without one stack check
of the radio scheduler
([decision 0125](../../documentation/decisions/0125-run-programs-with-their-own-stack-without-the-stack-pointer-check.md)).
The build tasks set this. Read the
[limits of the program](https://github.com/xila-project/applications/blob/main/executables/python/README.md#limits)
before you use it.

## Time zone

At start-up, the firmware loads the time zone setting
(`/configuration/system/time_zone.json`, seeded as UTC in the images) with
`xila::local_time::initialize`, before the shell or the startup application
starts, and every task gets it as the POSIX `TZ` variable. A missing or
invalid setting gives UTC and one warning.

The board crates pass these features to the firmware:

| Feature | What it links |
|---|---|
| `time-zone-command` | the `time_zone` shell command (show and set the time zone with a TZ string) |
| `time-zone-offset-form` | the UTC offset form of the Settings time zone section |
| `time-zone-names-<region>`, `time-zone-names-all` | the IANA zone names of the Settings zone selector, one feature per region |
| `time-zone-names-legacy-aliases` | the legacy aliases, for example `US/Eastern` |

| Board | Default | Flash used (partition) |
|---|---|---|
| `wt32-sc01-plus` | `time-zone-names-all`, `screen-idle`, `wasm-engine-wamr` | 2,699,360 bytes (5.5 MiB slot, 53.2 % free) |
| `wt32-sc01` | `wasm-engine-wamr`, `neural-network`, `time-zone-offset-form`, `package-installer`, `screen-idle` | 2,045,456 bytes (3.125 MiB, 37.6 % free) |
| `esp32-s3-qemu` | `time-zone-command`, `wasm-engine-wamr` | 2,168,848 bytes (3.3125 MiB, 37.6 % free) |
| `esp32-c3-qemu` | `time-zone-command` (no WebAssembly engine) | 637,040 bytes (2 MiB, 69.6 % free) |
| `esp32-s3-generic` | `time-zone-command`, `wasm-engine-wamr`, `package-installer`, `wifi-command` | 1,807,136 bytes (3,008 KiB, 41.3 % free) |
| `esp32-generic` | `time-zone-command`, `wasm-engine-wamr`, `package-installer` | 1,266,608 bytes (2 MiB, 39.6 % free) |
| `esp32-c3-generic` | `time-zone-command`, `wifi` (no WebAssembly engine) | 1,244,336 bytes (1,984 KiB, 38.8 % free) |
| `esp32-c6-qemu` | `time-zone-command` (engine: `wasm-engine-wasmi`, opt-in) | 716,224 bytes (2 MiB, 65.8 % free) |
| `esp32-c6-generic` | `time-zone-command`, `wasm-engine-wasmi`, `package-installer` | 1,662,736 bytes (2,496 KiB, 34.9 % free) |
| `esp32-p4-function-ev-board` | `time-zone-command` (engine: `wasm-engine-wasmi`, opt-in) | 611,008 bytes (3 MiB, 80.6 % free) |

The sizes are the application images that continuous integration built with
the default features of each board, on `main` at `8a695e10` (2026-12-23,
Rust 1.100). The `esp32-s3-qemu` size is a measurement of 2026-12-13:
continuous integration builds that board with debug features. The job summary
of each board build shows the current size.

System changes such as the time zone need root. Settings shows the time zone
read-only to a user that is not root. The boards with Settings leave the
`time_zone` shell command out, because Settings was meant to cover it. The
boards without Settings use the command, with `sudo`.

On the WT32-SC01 and WT32-SC01 Plus, a user therefore can change the time zone
only in the [first boot assistant](#first-boot-assistant). After the assistant
closes, also when the user skips the step, the time zone stays as it is, UTC by
default. A factory reset keeps the time zone. It removes the marker of
the assistant, so the assistant opens again after the creation of the first
account. The planned fix is the graphical elevation prompt of
[xila-project/applications#302](https://github.com/xila-project/applications/issues/302),
which lets Settings change it on every board. Enabling `time-zone-command` on
these boards was rejected: it costs flash, and the classic WT32-SC01 has little
left (platforms#377).

The WT32-SC01 Plus defaults to the zone names only: it ships the whole IANA
table and the raw TZ string editor, so the UTC offset form is opt-in through
`time-zone-offset-form` (the WT32-SC01, with no IANA table, keeps it as its
default). Cost on the WT32-SC01 Plus, measured on the firmware ELF as the bytes
stored in flash (code, read-only data and initial RAM contents), against the
same firmware built with `--no-default-features` (3,788,352 bytes):

| Features | Flash | Added |
|---|---:|---:|
| none of the above (Settings TZ string field only) | 3,788,352 | none |
| `time-zone-offset-form` (slim form) | 3,791,952 | 3,600 bytes |
| `time-zone-names-all` (default) | 3,801,496 | 13,144 bytes |
| `time-zone-offset-form`, `time-zone-names-all` | 3,803,508 | 15,156 bytes |

With the previous full offset form (custom DST rules, shift picker and
abbreviation fields), the same builds measured 3,795,172 bytes (form only,
+6,820) and 3,807,044 bytes (names and form, the old default, +18,692): the
slim form saves 3,220 bytes of form code (-47 %), 3,536 bytes on the
names-plus-form build, and the new default saves 5,548 bytes.

Build with `--no-default-features` and the features you need, for example
`--no-default-features --features time-zone-offset-form,time-zone-names-europe`.

When the storage has no trace of an account, the first login creates the first
account. A trace is an account record, a group record, or a home in `/users`
other than the home of root and the homes of services (Core decision record
0445). This rule also applies to a storage that an older firmware formatted, and
after a power cut at the first start. An Espressif board without a secure
entropy source does not permit the creation of the first account.

## Storage at boot

The firmware mounts LittleFS on the `storage` partition. It formats the
partition only when the partition is blank:

- the mount finds no valid LittleFS metadata; and
- neither of the first two blocks holds the LittleFS superblock magic
  (`littlefs` at byte 8).

An erased partition is blank. A partition that holds only data of another kind
is also blank.

In every other case the firmware does not format the partition. The mount can
still compact a long directory log (Core decision 0477). A read error, a
damaged superblock, a volume with another block count and a volume with
another record format are examples. The boot then stops, and the console
repeats this message every 10 seconds:

```text
Cannot mount the storage (...). The boot stops and does not change the storage. A different firmware version wrote it, or it is damaged. To keep its data, write only the firmware that wrote it, as an update. A full installation or an erase deletes all its data
```

After a read error, the message tells you to keep the storage: its data can be
intact.

To keep the files, copy the partition to the computer before you change or
erase it. Replace `BOARD` with the name of the board folder:

```sh
nanoflash read --board examples/boards/BOARD/manifest.toml --port "$FLASH_PORT" \
  --partition storage --output storage.img
```

The command restarts the board at the end. It does not replace an existing
file. A board without a `manifest.toml`, such as a QEMU board, has no such
command.

To delete the files, erase the partition. The firmware formats it at the next
boot:

```sh
mise run run:espflash -- erase-region --port "$FLASH_PORT" OFFSET SIZE
```

The WT32 boards also have a task that deletes the files. It flashes the
firmware and writes the seeded storage image over the partition. The partition
is not erased, so the firmware does not format it at the next boot:

```sh
mise run flash:wt32-sc01-erase-storage
mise run flash:wt32-sc01-plus-erase-storage
```

The same rule applies after a layout change. A partition that starts at a new
offset usually holds no superblock there, so the firmware formats it. A
partition that keeps its offset and changes its size still holds the old
superblock, so the firmware keeps it. Erase it to format it. A power loss
during the first format can also leave the magic without a valid file system.
Erase the partition in that case.

### WT32-SC01 boards with the earlier layout

The classic WT32-SC01 had its `storage` partition at `0x250000` with the size
`0x1B0000`. It is now at `0x330000` with the size `0xD0000`. The firmware does
not find the old file system, and `mise run flash:wt32-sc01` does not write a
new one. If the firmware formats the new partition, the board starts without
shortcuts and without seeded applications. If the boot stops with the message
above, the new partition holds other data.

The new firmware partition includes a part of the old storage. To keep the
files, copy the old storage before you flash the new firmware:

```sh
mise run run:espflash -- read-flash --port "$FLASH_PORT" 0x250000 0x1B0000 storage.img
```

Do not write this copy to the new partition, which is smaller than the old file
system. Then run `mise run flash:wt32-sc01-erase-storage`. It writes the
firmware and the seeded storage image, and deletes all files.

## Build and flash the ESP32-P4 firmware

Only chip revisions **v3.0 and later** are supported by `esp-hal` 1.3.0.
The image assumes **16 MiB of flash**, as on the ESP32-P4X-Function-EV-Board (chip revision v3.1 or later, 32 MiB of PSRAM). The older ESP32-P4-Function-EV-Board carries pre-v3 silicon, which this image refuses to boot.
Check the chip revision and flash capacity on your board before flashing.
The firmware adds detected external pseudo-static memory (PSRAM) to the
internal heap and keeps LittleFS in the 12.8 MB `storage` partition of
`esp32-p4-function-ev-board/partitions.csv`.
The default firmware reserves ADC1 as a continuous entropy source for
`/devices/random/source`. On blank storage, the first login creates the first
account. The optional [`analog-input` feature](esp32-p4-function-ev-board)
assigns ADC1 to GPIO 20.

The `watchdog` feature is off by default until the timer group watchdog
passes a hardware test. Build with `--features watchdog` to test the
30-second watchdog. The driver applies the configuration update strobe
that esp-hal 1.2.3 still omits on ESP32-P4. See
[Platforms #364](https://github.com/xila-project/platforms/issues/364).

From the repository root on Linux with Clang and unzip installed:

```sh
mise run build:esp32-p4-function-ev-board
```

This builds for `riscv32imafc-unknown-none-elf` with the pinned Rust
toolchain and uses the pinned espflash to merge the bootloader, partition
table, and firmware into `target/espressif-emulator/esp32-p4-function-ev-board-flash.bin`.
Build with `--features native-dev` on the board crate to add the developer-only
handler for raw ELF executables.

Connect the board's programming port to your computer. On the
[ESP32-P4X-Function-EV-Board][board], use the USB Serial/JTAG port.
If automatic entry into download mode fails, hold **BOOT**, press and
release **RESET**, then release **BOOT**. Set `FLASH_PORT` to the device
path of the programming port, then flash the executable produced by
the build task:

```sh
mise run run:espflash -- flash --chip esp32p4 --port "$FLASH_PORT" \
  --flash-size 16mb --flash-mode dio \
  --partition-table examples/boards/esp32-p4-function-ev-board/partitions.csv --partition-table-offset 0x8000 \
  target/espressif-emulator/esp32-p4-function-ev-board.elf
```

Firmware messages and the command-line shell use UART0 at 115200 baud. On
boards that expose UART0 on the header, connect a 3.3 V serial adapter's
receive line to GPIO37, its transmit line to GPIO38, and its ground to board
ground. Set `CONSOLE_PORT` to the adapter's device path, start the monitor,
and reset the board to see the startup messages and shell login prompt:

```sh
mise run run:espflash -- monitor --chip esp32p4 --port "$CONSOLE_PORT"
```

Look for `Xila: LittleFS mounted`, the heap report, and the `User name:`
shell login prompt. Continuous integration builds the flash image.

## Build and flash the WT32-SC01 Plus firmware

The `wt32-sc01-plus` board is Wireless-Tag's WT32-SC01 Plus: 16 MB of flash and 2 MB of quad SPI PSRAM, which the firmware
adds to the heap. The board's USB-C port is wired to the chip's built-in USB
Serial/JTAG controller (USB identifier 303a:1001), with no USB to UART bridge,
so the console, the logger and panic messages use that controller instead of
UART0. At boot, a self-test allocates 1 MiB from the heap and checks that it
lands in PSRAM and keeps its contents.

Espressif does not support the compare-and-set instruction (S32C1I) on PSRAM:
nothing assures that it is atomic there, and a race would raise no exception.
The board build passes `-C target-feature=-s32c1i` through the Cargo profile,
so every atomic operation calls a function of `xila-drivers-espressif`
(`src/atomics.rs`) that uses the instruction for internal memory and a critical
section for the external window, and the C code is built with
`-mdisable-hardware-atomics`. The build checks the ELF and fails if the
instruction appears outside the one Xila function and the precompiled Wi-Fi
library. Build through the `mise` tasks or
`tools/dev/build_espressif_image.sh`: a plain `cargo build` of the board
refuses to compile, because it would put the instruction back on PSRAM. See
decision 0029.

The 3.5-inch 480 × 320 ST7796 panel runs on the 8-bit 8080 bus of the chip's
LCD_CAM peripheral, with DMA, through `mipidsi`: each LVGL flush is one
`set_pixels_raw` call, one address window and one DMA transfer of LVGL's draw
buffer (40 rows, in internal SRAM, rendered in the panel's byte order). The
FT6336U touch panel is polled over I²C, and the backlight is on GPIO45,
dimmed by a 25 kHz LEDC PWM signal (see "Backlight brightness" below). Two
sessions run side by side, each with its own login: the graphical shell on the
screen and the command-line shell on the USB console. The firmware mounts the
WebAssembly runtime at `/applications/executables/wasm` with the WAMR classic
interpreter by default (applications decision 0047). The pins come from
Wireless-Tag's datasheet and are listed in `src/firmware/screen.rs`.

**Font glyphs.** The default `latin-glyphs` feature adds the French, German,
Spanish, Italian, Portuguese and Polish alphabets to the fonts, so that file
and network names in these languages draw. It costs 29,840 bytes of flash.
Build with `--no-default-features` and the other features that you need to
leave it out. A build of one locale (`EMBEDDED_I18N_LOCALE`) has the alphabet
of that language without the feature (decision
[0046](../../documentation/decisions/0046-board-font-glyph-sets.md)). The
[keyboard layouts](#on-screen-keyboard-layouts) add their alphabets too.

From the repository root, after `mise run setup:espressif-rust`, install the
locked npm packages once: Xila's graphics converts its fonts at build time
with the `lv_font_conv` they provide, from `node_modules` at the repository
root. Then build:

```sh
npm ci
mise run build:wt32-sc01-plus
```

This writes the firmware to `target/espressif-emulator/wt32-sc01-plus.elf` and
a merged 16 MiB flash image, `target/espressif-emulator/wt32-sc01-plus-flash.bin`.

Add `-- --features debug-log` for debug-level console logging with the display
summary described for the [WT32-SC01](#build-and-flash-the-wt32-sc01-firmware).
The theme keeps its default rendering mode on this board: its bus sends a
whole frame in 15 ms against 61 ms, and its frame times have not been measured
yet.

**The merged image overwrites the stored data.** It spans the whole flash,
including the erased `storage` partition of
[layout.toml](wt32-sc01-plus/layout.toml), where the LittleFS file system
lives. A raw write of it at offset zero replaces that partition: the accounts,
the installed applications and every stored file are lost. Use it only to
provision a fresh or wiped board. To upgrade a board that already has the
current partition layout and keep its storage, flash the ELF instead (it writes
the boot loader, the partition table and the application, never the `storage`
partition), or write only the application (below). A board with an older
partition layout does not keep its storage this way: see the migration below.
Connect the board's USB-C port and set `FLASH_PORT` to its device path
(`/dev/ttyACM0` on Linux).

The task keeps the storage partition. This is safe only when the storage
partition of the board has the same table entry as in
[layout.toml](wt32-sc01-plus/layout.toml). Before it writes, the task reads the
partition table at `0x10000` with espflash and compares it with the table of the
layout. If only other partitions differ, the task replaces the table and the
files stay. If the storage partition differs, the task stops, because the files
would be lost. It then prints the command that backs up the old storage and the
command that continues (see the migration below). A board with an erased
partition table passes the check. If a write of the table stopped before its
end, the task also stops, but the files are still in their place: run it again
with `XILA_ACCEPT_LAYOUT_CHANGE=1`.

Flash the board with nanoflash:

```sh
export FLASH_PORT=/dev/serial/by-id/BOARD-NAME
mise run flash:wt32-sc01-plus
```

The task writes the ESP-IDF v6.1.1 bootloader at 80 MHz, the partition
table at `0x10000` and the QIO application at 80 MHz into `firmware-a`. It
erases `update-state`, so the bootloader starts `firmware-a`. The bootloader
switches the flash chip to quad I/O. It has the trial boot and the rollback of
over-the-air updates (decision 0073).
`mise run check:espressif-bootloaders wt32-sc01-plus` builds the bootloader again from the
pinned ESP-IDF release and compares it with the committed `bootloader.bin`.

To write only the application, leave the installed bootloader, partition table
and storage untouched. The board partition table must already match
[layout.toml](wt32-sc01-plus/layout.toml), and the board must start
`firmware-a`: after an over-the-air update to `firmware-b`, the bootloader
ignores the new `firmware-a`. Use the full task in that case:

```sh
mise run build:wt32-sc01-plus-application
mise run run:espflash -- write-bin --chip esp32s3 --port "$FLASH_PORT" \
  0x20000 target/espressif-emulator/wt32-sc01-plus-application.bin
```

An application-only update keeps the flash mode of the bootloader that is
already installed. Run the full `mise run flash:wt32-sc01-plus` task once when
the board has an older bootloader.

The CPU runs at 240 MHz, where esp-hal starts the ESP32-S3 at 80 MHz, and the
flash and the PSRAM at 80 MHz, the flash in quad I/O mode.

The boot benchmark is opt-in, so that normal boots stay fast and quiet. To
include it, pass the board crate's `boot-benchmark` feature to the build, then
flash as above:

```sh
mise run build:wt32-sc01-plus -- --features boot-benchmark
```

After the PSRAM self-test, the `Xila: boot benchmark` lines give the clocks,
the flash read mode, and the time of a CPU loop (1,000,000 iterations), of a
fixed 256 KiB flash read and of a 512 KiB PSRAM write and read. The memory
lines report the byte count and the throughput. The flash read covers a
read-only buffer that the benchmark links into every build with the feature,
read from a cold cache, so the figures compare between builds. The benchmark
adds the buffer's 256 KiB to the application, and it is absent from the default
build.

The `usb-human-interface` feature moves the console and adds a USB human
interface emulation device on the same cable: the ESP32-S3's single USB PHY goes
to the USB OTG controller, and one composite device carries the CDC-ACM console
and a HID keyboard, media remote, mouse and system control. Build it with the
feature and flash the ELF as above:

```sh
mise run build:wt32-sc01-plus-usb-human-interface-application
mise run flash:wt32-sc01-plus-usb-human-interface
```

The host then sees the pid.codes test pair `1209:0001`: a composite device with
a CDC-ACM serial port (the console, `/dev/ttyACM0` on Linux) and HID interfaces.
See the [WT32-SC01 Plus README](wt32-sc01-plus/README.md#usb-console-and-human-interface-emulation)
for the details, the limits and how to check the device on Linux, Windows and
macOS. Flashing the default firmware back the same way restores the USB
Serial/JTAG console (`303a:1001`) and espflash's auto-reset.

The first boot on a blank partition formats it (see
[Storage at boot](#storage-at-boot)). The LittleFS partition has 992 blocks of
4096 bytes. Look for the PSRAM size, `Xila: PSRAM self-test passed`,
`Xila: LittleFS mounted`, the graphics and touch controller lines, the heap
report and the `User name:` prompt.
Once the shell session starts, the console shows only warnings and errors from
the log, a few per second at most, so that they do not bury the session.

To seed the `storage` partition with the native application shortcuts
(Activity, File manager, Settings and Terminal), the official package registry,
and the Calculator, Clock, Digits, Pixel Painter, Serpent, Story Writer, Synth,
Text Editor, Tile Merge and Weather WebAssembly application bundles, build the
raw 4096-byte-block LittleFS image. The task reads the image size from the
`storage` row of [layout.toml](wt32-sc01-plus/layout.toml).

The task downloads the signed bundles that
[bundles.lock.json](../../tools/fs_image/profiles/bundles.lock.json) pins and
verifies them. Set `XILA_BUNDLES_DIR` only when testing locally built bundles.
`tools/bundle_applications.sh` packages Story Writer with the other applications
of the native and browser profiles.
See the [seed image documentation](../../tools/fs_image/README.md) for the
bundle inputs.
Writing the image at the partition offset replaces its existing contents.

Digits uses the neural network loader at `/devices/nn/cpu`. Nanoglia's portable
kernels run the model's floating-point fully connected and softmax operators.
The 102,644-byte model needs about 201 KiB of PSRAM during loading and 100 KiB
while open. The guest keeps its own 100 KiB model copy in WebAssembly linear
memory and reserves a 64 KiB stack there. With tensor and guest runtime memory,
budget roughly 300 KiB steady and 400-450 KiB during loading. These are estimates
from the allocation sizes. The loader caps the staging buffer at 256 KiB.
Weather requires a Wi-Fi connection.

**Multicast DNS.** The default `multicast-dns` feature starts the Core
responder, so the board answers multicast DNS queries and is reachable as
`<host name>.local` from the network
([platforms#382](https://github.com/xila-project/platforms/issues/382), Core
decision 0349). On 2026-12-18 it cost 22,016 bytes of flash (application image
2,823,392 to 2,845,408 bytes of the 4,194,304-byte firmware partition) and 24
bytes of static RAM (236,668 to 236,692 bytes) on this board. The host name
comes from `/configuration/system/multicast_dns.json`, written by root only;
without the file, the board answers as `xila-` followed by six hexadecimal
digits of its Wi-Fi MAC address. Build with `--no-default-features` and the
other features that you need to leave the responder out. The native example
answers on its TAP interface the same way.

**Migration from layout revision 2.** Revision 2 had two 6 MiB firmware slots.
Revision 3 has two 5.5 MiB slots and the `code-store` partition
([decision 0117](../../documentation/decisions/0117-code-store-partition-on-the-wt32-sc01-plus.md)).
The storage partition does not move.

The installation deletes the files. The board page of Xila, which writes a board
from the browser, refuses to update a board with revision 2 and offers only the
installation. `wt32-sc01-plus-install.json` is the
same installation.

Only the files of the release of 28 December 2026 or a later build can stay. An
older build with revision 2, for example the release of 22 December 2026, has
another storage format. The new firmware does not start with it, and it cannot
read the files, which stay in the flash memory. Keep the older build, or select
**Install**, which deletes the files. If you wrote the new update file on such a
board, write the update file of the older release to get the files back.

To keep the files, do not select **Install**. Use one of these two ways:

- `mise run flash:wt32-sc01-plus`. It writes the new partition table, starts
  `firmware-a` and keeps the files. It needs a checkout of this repository.
  The task builds the default firmware, without `console_management` and without
  the verified HTTPS client. For the board page and the package registry, write
  the released firmware after it, with nanoflash and `wt32-sc01-plus-update.json`.
- `wt32-sc01-plus-update.json` with nanoflash. It writes only the firmware. The
  board keeps its files and its old table, and works without a `code-store`
  partition.

An over-the-air update cannot change the table. The update manifest names the
table by its SHA-256, so a board refuses an update for the other revision.

**Migration from layout revision 1.** Revision 1 had one 4 MiB factory
partition at `0x10000` and 12,517,376 bytes of storage at `0x410000`. Revisions 2
and 3 have two firmware slots and 4,063,232 bytes of storage at `0xC20000`
(decisions 0073 and 0117). The migration erases the existing storage data: the files are
at another offset in the new layout. Back up the old storage partition first.
The manifest gives the new layout, so give the old offset and size:

```sh
nanoflash read --board examples/boards/wt32-sc01-plus/manifest.toml \
  --port "$FLASH_PORT" --address 0x410000 --size 0xBF0000 \
  --output storage-backup.bin
```

Then run `mise run flash:wt32-sc01-plus-erase-storage`, or run the firmware
task above with `XILA_ACCEPT_LAYOUT_CHANGE=1` and write the storage image at the
new offset below. Without this variable, the firmware task stops on a board
with revision 1 (see above).

Do not use a release update file (`wt32-sc01-plus-update.json`) across a
layout change. An update file writes only the firmware and keeps the partition
table that is on the board. nanoflash compares that table only with the options
`--expect-partition-table` and `--partition-table-offset 0x10000`.
Between revisions 2 and 3, the board starts if its storage has the format of the
new firmware (see above), but it keeps the table of the other revision. To
replace the table and keep the files, run `mise run flash:wt32-sc01-plus`.

In two other cases, the board does not start after the update file:

- The update file of a revision 2 or 3 release on a revision 1 board. It erases
  `0x11000` to `0x13000` and writes the firmware at `0x20000`. Both ranges are
  inside the factory application at `0x10000`.
- The update file of a revision 1 release on a revision 2 or 3 board. It writes
  the firmware at `0x10000`, over the partition table.

In these two cases, run the full installation (`wt32-sc01-plus-install.json`),
which deletes the files and accounts.

```sh
XILA_BUNDLES_DIR=/path/to/bundles mise run image:wt32-sc01-plus
mise run run:espflash -- write-bin --chip esp32s3 --port "$FLASH_PORT" \
  0xC20000 target/seed/wt32-sc01-plus/storage.img
```

The seeded image carries the seed marker. On first boot the firmware creates
the `sudo` group without reformatting the partition, but no account. The first login prints `No account exists. Create an account.`,
then asks `User name: `, `New password: ` and `Confirm the new password: `.
It creates the first account before the session starts. The account's primary
group is its own private group; it also gets membership in the `sudo` group.

**Single-application device.** A board can boot directly into one application
instead of the graphical shell, a clock or a dashboard for example, when its
storage holds `/configuration/system/startup.json` (see
[the startup application](../../firmware/startup_application/README.md)). The
firmware stays the same. The `wt32-sc01-plus-clock` profile builds a storage
image that starts Clock as the dedicated `clock` user. This user cannot log
in or use `sudo`. The image contains one WebAssembly application:

```sh
XILA_IMAGE_PROFILE=wt32-sc01-plus-clock XILA_BUNDLES_DIR=/path/to/bundles mise run image:wt32-sc01-plus
mise run run:espflash -- write-bin --chip esp32s3 --port "$FLASH_PORT" \
  0xC20000 target/seed/wt32-sc01-plus-clock/storage.img
```

The Clock then fills the screen with no login or status bar, and starts
again whenever it ends. The serial console session keeps running for
maintenance. If the configuration is invalid or the application cannot start,
the console shows why and the graphical shell starts instead. Boards with a
touch display get Core's system on-screen keyboard in this mode too, for the
startup application's text fields.

[board]: https://docs.espressif.com/projects/esp-dev-kits/en/latest/esp32p4/esp32-p4x-function-ev-board/user_guide.html

## Build and flash the WT32-SC01 firmware

The classic Wireless-Tag WT32-SC01 uses the ESP32-WROVER-B module and runs
the CPU at 240 MHz. It starts the command-line shell on UART0 at 115200 baud
through the CP210x bridge and starts the graphical shell when the display
initializes.
The 192 KiB runtime heap comprises 96 KiB in primary DRAM and 96 KiB in
DRAM2 reclaimed after ESP-IDF bootloader handoff. The rest of primary DRAM
holds static data and the main stack (89,920 bytes in the default build; the
link fails below 40 KiB, see [main_stack.x](wt32-sc01/main_stack.x)). The ESP32
can directly map 4 MiB of the module's 8 MiB of PSRAM. The firmware adds that
mapping to the heap as region 2: allocations of 4 KiB or more go there first,
and smaller ones only when the internal regions are full. See the
[Wireless-Tag datasheet][classic-board], [Espressif module datasheet][wrover]
and [ESP32 external RAM guide][external-ram].

PSRAM on this chip needs the measures that ESP-IDF takes:

- **Cache erratum (revision v1).** A write to PSRAM followed closely by a read
  of the same address can be lost ([erratum CPU-3.9][esp32-errata]). All code
  is built with the compiler workaround: Rust through the target's Rust flags
  in `.cargo/config.toml`, and C (LittleFS, LVGL) through
  `-mfix-esp32-psram-cache-issue` in `tools/dev/build_espressif_image.sh`.
  The ROM's `memcpy`, `memmove` and `memset` are not built with it, so calls
  that write to PSRAM run loops of `xila-drivers-espressif`
  (`src/rom_memory.rs`) in their place.
- **Atomic operations.** Espressif does not support the compare-and-set
  instruction (S32C1I) on PSRAM. One uncontended instruction gives the right
  result on this board, but nothing assures that it is atomic there, and a
  race would raise no exception. The target disables the `s32c1i` feature and
  the C code is built with `-mdisable-hardware-atomics`, so every atomic
  operation calls a function of `xila-drivers-espressif` (`src/atomics.rs`)
  that uses the instruction for internal memory and a critical section for
  PSRAM. The build fails if the instruction appears anywhere else in the
  firmware.
- **DMA and flash.** SPI DMA cannot read PSRAM: the draw buffers are allocated
  in internal SRAM, and the display bus sends any other buffer through the
  FIFO. The flash routines get a transfer buffer on the stack, and the stacks
  are internal.

At boot the PSRAM self-test checks a 1 MiB allocation and readback, the atomic
operations on values in PSRAM, fills and copies, and a reference-counted
allocation in PSRAM.

The graphical shell shows the login screen on the 480 × 320 ST7796S and
accepts input from the FT6336U touch panel. The boot log reports the draw buffer
size, the FT6336U identifiers and the used and free bytes in heap regions 0, 1
and 2 after graphics starts.

| Signal | ESP32 GPIO |
|---|---|
| HSPI MOSI, clock, chip select | 13, 14, 15 |
| LCD command/data, reset, backlight (active high, LEDC PWM) | 21, 22, 23 |
| FT6336U I²C data and clock | 18, 19 |
| FT6336U interrupt (polled instead) | 39 |

The [Wireless-Tag schematic][classic-schematic] and
[reference firmware pin definitions][classic-reference] document the wiring.
The display uses write-only SPI with DMA at 40 MHz (the 80 MHz APB clock
divided by two). Its 25 ns cycle is faster than the
[ST7796S timing specification][st7796s] minimum of 66 ns for writes, as is
common with this panel; it was checked on a WT32-SC01 for a clean image and
working touch. If a panel shows corrupted pixels, set
`BUS_FREQUENCY_KILOHERTZ` to `13_334` (divider six, 75 ns), the fastest
in-specification setting: esp-hal rounds the divider up, so `13_333` would run
at 11.4 MHz.
ESP32 SPI DMA requires internal SRAM, so the two RGB565 draw buffers live
there: 480 × 20 × 2 = 19,200 bytes each, 38,400 bytes in all, about 20% of
the 192 KiB heap. LVGL renders into one buffer while DMA sends the other to
the panel; panel commands go through the 64-byte SPI FIFO instead of DMA.
Invalidated areas are widened to an even number of columns so that every
transfer is a multiple of 4 bytes, which ESP32 SPI DMA needs to read the
buffer in place. LVGL refreshes the display and polls the touch panel every
16 ms.

The theme renders in Xila's light mode on this board (`light_rendering` in
`src/firmware/screen.rs`): state changes and the scrolls that LVGL animates
take one frame, and a modal backdrop does not dim what is behind it. The bus
alone needs 61 ms for a whole frame, so a 400 ms animation over most of the
screen could only show three or four of its steps, each a full redraw.

Build with `--features debug-log` to enable debug-level console logging,
including a display summary every two seconds while the screen changes. Write
this build with `nanoflash`. The task `flash:wt32-sc01` builds the firmware
again with the default features:

```sh
mise run build:wt32-sc01-application -- --features debug-log
export FLASH_PORT=/dev/serial/by-id/BOARD-NAME
mise exec -- nanoflash flash --board examples/boards/wt32-sc01/manifest.toml --port "$FLASH_PORT"
```

A summary has this form (the figures here only show the format):

```text
Display performance: 5.1 frames/s (10 frames, 118 flushes, frame average 96.2 ms, maximum 190.4 ms, flush average 61.0 ms, wait average 22.3 ms; per frame 6.4 invalidations of 131520 pixels, 113280 pixels flushed; largest invalidation 139200 pixels by lv_list)
```

The times tell how long a frame takes; the last part tells why. `pixels
flushed` is what LVGL redrew, once it had joined the invalidated areas, out
of 153,600 for the whole screen. `invalidations` counts the areas as they
were invalidated, and their pixels count overlapping areas once each, so
that sum can exceed the screen. The largest invalidation of the two seconds
is named after the class of the deepest object that contains it. The
WT32-SC01 Plus has the same feature.

The feature also logs each task that holds the executor for more than 5 ms in
one poll, when the poll is the longest one of that task since it started:

```text
Long poll: 12345 us in task 7 (Graphics)
```

`log --level warning` prints these lines again from the log ring.

[classic-schematic]: https://robu-prod-media.s3.ap-south-1.amazonaws.com/uploads/2021/12/WT32-SC01DataSheetV3.4-with-nuts.pdf
[classic-reference]: https://github.com/wireless-tag-com/WT32-SC01/blob/87f3c38dcfe6ee5a3d0f32776817e7d97576f240/main/board.h
[st7796s]: https://dl.espressif.com/dl/schematics/ST7796S_SPEC_V1.0.pdf

```sh
mise run setup:espressif-rust
mise run build:wt32-sc01
```

WT32-SC01 modules carry ESP32 revision v1.0 silicon, older than esp-hal's
default minimum (v3.0), so the build lowers `ESP_HAL_CONFIG_MIN_CHIP_REVISION`
to v1.0; the PSRAM cache workaround above covers that revision's erratum. The
firmware stops at startup on a revision v0.0 chip.

On the 4 MiB flash, the factory application has 3.125 MiB from `0x10000` to
`0x330000`. LittleFS uses 832 KiB from `0x330000` to `0x400000`.

**Migration from an earlier factory layout.** Back up your storage data
before upgrading. Flash the firmware with the new partition table, then
reflash the storage image at `0x330000`. The old storage partition overlaps the
new factory partition. Restore saved files after the upgrade.

```sh
export FLASH_PORT=/dev/serial/by-id/BOARD-NAME
mise run flash:wt32-sc01
```

The default board profile runs WebAssembly with the WAMR classic interpreter
([applications decision 0047](https://github.com/xila-project/applications/blob/main/documentation/decisions/0047-run-guests-with-wamr-classic-by-default.md),
[applications#403](https://github.com/xila-project/applications/issues/403)).
It also enables the neural-network loader and the `package` installer.

The build compiles WAMR with Espressif Clang: `tools/dev/build_espressif_image.sh`
defaults `WAMR_ESP_CLANG` to the clang of the pinned `esp` toolchain. To build
the same profile with Wasmi instead, disable the default features and name
the default ones again with the engine swapped:
`mise run build:wt32-sc01-elf -- --no-default-features --features keyboard-azerty,keyboard-qwertz,wasm-engine-wasmi,neural-network,time-zone-offset-form,package-installer,package-slh-dsa-sha2-128s,screen-idle,watchdog`.
When both engine features are enabled, the build selects WAMR.
The feature `wasm-task-metrics` gives the task metrics to guests, see
[WebAssembly launch limits](#webassembly-launch-limits).
The signed format 3 seed contains Calculator and Digits. It also contains named
shortcuts for Activity, File Manager, Settings and Terminal. Set
`XILA_BUNDLES_DIR` only when testing locally built bundles. The second command
below deletes all stored files.

```sh
mise run image:wt32-sc01
mise run flash:wt32-sc01-erase-storage
```

The default application image uses 2,125,600 bytes and leaves 1,151,200 bytes
free in the factory partition (measured 2026-12-13 with the WAMR classic engine
as the default on main at 834e1f30, Core 168409e9 and Applications c130b25d;
the Wasmi fallback build of the same features uses 2,821,664 bytes). The two
signed bundles have 252,484 bytes of
extracted content, including their hybrid signatures. The seeded LittleFS image
has 208 blocks of 4096 bytes. After the first start and the first account, 52
blocks are free. The first launch of the two applications takes 18 of them.
A second account can also start the two applications, and 14 blocks then stay free.
Hardware Lab takes 27 blocks, and with it only two of the three applications start
([#853](https://github.com/xila-project/platforms/issues/853)). Tile Merge takes
23 and Serpent 26, so the seed leaves these games out too
([#411](https://github.com/xila-project/platforms/issues/411)). The task checks this space, see
[Space for the first use](../../tools/fs_image/README.md#space-for-the-first-use).
The installer lets users install packages on the board. An installation needs
more space than the installed files: 52 free blocks were not sufficient for
Calculator (95,744 bytes). Remove a seeded application first. The official registry and the official packages
use Ed25519 plus SLH-DSA-SHA2-128s hybrid keys. The default features of the
WT32-SC01 and WT32-SC01 Plus include `package-slh-dsa-sha2-128s`, which verifies
them
([decision 0063](../../documentation/decisions/0063-verify-hybrid-signatures-on-wt32-boards.md)).
Hardware validation is pending. See [#375](https://github.com/xila-project/platforms/issues/375).

**Wi-Fi.** The default firmware has no Wi-Fi, so Settings has no Network tab.
Wi-Fi does not link together with the default features: the code overflows the
flash region and the main stack falls below its 40 KiB minimum. The Wi-Fi build
has no link-time optimization. `mise run check:wt32-sc01-wifi` builds a
Wi-Fi-only firmware. It disables all default features, including WebAssembly,
the neural-network loader, the UTC offset form of Settings and the installer. Calculator and
Digits cannot start on it. Its application image uses 2,684,400 bytes and its
main stack has 50,688 bytes. No release file contains it, and it has not run on
a board. The `wifi` feature also answers multicast DNS queries, so the board is
reachable as `<host name>.local` ([platforms#382](https://github.com/xila-project/platforms/issues/382));
on 2026-12-18 the responder cost 24,192 bytes of flash (application image
2,363,600 to 2,387,792 bytes of the 3,276,800-byte firmware partition, 889,008
bytes left free) and no static RAM on this build.

On the earlier PSRAM heap build (#203), the board reported a 4,390,912-byte
global heap and a main stack high-water mark of 23,632 bytes out of 79,348
bytes.

Look for `Xila: board WT32-SC01`, `Xila: PSRAM 4194304 bytes (registered: true)`,
`Xila: PSRAM self-test passed`, `Xila: PSRAM atomics self-test passed`,
`Xila: PSRAM copy self-test passed`,
`Xila: PSRAM shared allocation self-test passed`, `Xila: LittleFS mounted`,
`Random generator works`, the two internal heap regions and the PSRAM
region, and `Xila: main stack high-water … bytes (estimate)` before the `User name:`
prompt. The estimate is the deepest use of the main stack since the start. Each
console shell prints it again, so type `exit` after a workload to see the
current value. On first boot, the seeded or freshly formatted
file system has no account. The console prints `No account exists. Create an
account.` and asks for a user name, a new password and its confirmation. It
creates the first account with membership in the `sudo` group; the account's
primary group is its own private group.
The display and touch bring-up is tracked in [issue #177][classic-issue].

[classic-board]: https://files.seeedstudio.com/products/102991455/WT32-SC01-datasheet.pdf
[wrover]: https://documentation.espressif.com/esp32-wrover-b_datasheet_en.html
[external-ram]: https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-guides/external-ram.html
[esp32-errata]: https://docs.espressif.com/projects/esp-chip-errata/en/latest/esp32/03-errata-description/index.html
[classic-issue]: https://github.com/xila-project/platforms/issues/177

## 1-Wire on the boards

Build with `--features one_wire` to mount the standard-speed bus at
`/devices/one_wire/one_wire0`. The feature reserves the data pin and removes
its GPIO node.

| Board | Header data pin | RMT transmit | RMT receive |
|---|---|---:|---:|
| WT32-SC01 | IO27 (GPIO 27) | 0 | 1 |
| WT32-SC01 Plus | J5 pin 6, EXT_IO4 (GPIO 13) | 0 | 4 |
| ESP32-S3 development board | GPIO 7 | 0 | 4 |

Each channel uses one RMT memory block and a 1 MHz tick. The display backlight
of the WT32 boards uses LEDC. No board firmware of this table has another RMT
user.

Connect the sensor data line to the header pin. Connect a 4.7 kOhm resistor
between data and 3.3 V. Connect the sensor power to 3.3 V and use a common
ground. The bus uses open-drain signaling with an external pull-up. Use
external sensor power for devices that need a strong pull-up.

## Backlight brightness

Both WT32-SC01 boards drive their backlight pin with the LED controller
(LEDC, low-speed timer 0 and channel 0) at 25 kHz with a 10-bit duty: above
the audible range and far above any visible flicker.
`firmware::backlight::attach` wraps the panel's screen device in the shared
`BacklightScreenDevice`, which implements the brightness commands of Core's
screen contract. The backlight stays off until the panel holds a black frame,
then starts at full brightness; restoring the saved appearance at boot and at
login then sets the user's level from Settings, which never goes below about
10 %. Other boards, and the native and browser examples, report brightness as
unsupported, and Settings hides its slider there.

## Software renderer formats

`config/lvgl/lv_conf.h` compiles LVGL blend code only for the pixel formats
that Xila draws: `RGB565`, `RGB565_SWAPPED`, `ARGB8888` and `A8`. A board that
draws another format, for example images or canvas buffers, enables
`xila/graphics_software_draw_<format>`, in its `Cargo.toml` or with
`--features`. A horizontal gradient needs
`xila/graphics_software_draw_rgb888`. A draw in a format without its feature
draws nothing, and the build reports no error. See the
[Core graphics README](https://github.com/xila-project/core/blob/main/subsystems/graphics/README.md#software-renderer-formats).

[core#1006](https://github.com/xila-project/core/issues/1006) records the flash
memory that this set saves on the WT32-SC01.

## On-screen keyboard layouts

The WT32-SC01 and the WT32-SC01 Plus enable `keyboard-azerty` and
`keyboard-qwertz` by default. The language of the build selects the default
layout. The user can select another layout in Settings, in the Appearance
section. AZERTY adds a page of accented letters to each layout and the French
alphabet to the fonts. QWERTZ adds the German alphabet (decision
[0097](../../documentation/decisions/0097-offer-keyboard-layouts-on-the-wt32-boards.md)).

## Screen idle

Both WT32-SC01 boards enable the `screen-idle` board feature by default. It
turns on `xila/screen_idle` in Core and `screen_idle` in Settings
([core#1095](https://github.com/xila-project/core/issues/1095),
[platforms#358](https://github.com/xila-project/platforms/issues/358)): after
the dim timeout the backlight drops to a quarter of the saved level, after the
off timeout it turns off, and the first input on a dark screen wakes it without
reaching the application. Both timeouts are zero by default, so the screen
stays at the saved level until they are set in the Settings appearance section,
which offers them only on a screen with brightness control. The Nano 33 BLE
leaves the feature off. Measured on 2026-12-11 with the pinned Espressif Rust
1.100.0.0 toolchain, against the same build without `screen-idle`: the
application image grows by 5,632 bytes on the WT32-SC01 and drops by 752
bytes on the WT32-SC01 Plus, and static RAM grows by 16 bytes on both boards.
With the feature off, both boards build to the same sizes as `main` (the
image within 96 bytes), so it adds no code when disabled.

## First boot assistant

Both WT32-SC01 boards enable the `first-boot-assistant` board feature by
default. After the login screen creates the first account, a skippable
assistant offers to join a Wi-Fi network and to set the time zone
([applications#529](https://github.com/xila-project/applications/issues/529)).
The classic WT32-SC01 does not enable `wifi` by default, so its assistant
shows only the time zone step. The assistant runs until the user closes it once. After a
power loss, it opens again at the next login of an account in the `sudo` group.
A factory reset makes it run again.

Measured on 2026-12-18 with the pinned Espressif Rust 1.100.0.0 toolchain,
against the same build without the feature:

- WT32-SC01 Plus: the application image grows by 12,656 bytes and static RAM
  grows by 16 bytes.
- WT32-SC01: code and read-only data (`.text` and `.rodata` sections of the
  ELF) grow by 10,272 bytes. `.data` does not change. This figure does not
  include the `sudo` group check, which adds 144 bytes on the Plus.

To leave the assistant out, build with `--no-default-features` and the other
default features.

## Notifications

Both WT32-SC01 boards enable the `notifications` board feature by default. A
program or a service can show a message to the user
([core#1292](https://github.com/xila-project/core/issues/1292)):

```sh
echo "2Rain in one hour" > /devices/notifications
```

The first digit is the level: 1 for an error, 2 for a warning and 3 for an
information. The title follows. An optional text can follow after a line break.
The [graphical shell](https://github.com/xila-project/applications/blob/main/executables/shell/graphical/README.md#notifications)
shows one message at a time in a banner below the status bar.

Limits:

- A title has at most 48 bytes, and a text at most 128 bytes. The write of a
  longer message fails.
- The queue has six messages, with at most two for each program. The third message
  of a program replaces its oldest one. A full queue loses messages: a new message
  replaces an older one, or its write fails. The queue is in RAM, so a restart
  deletes the messages.
- The banner closes after 5 seconds, or after a tap. An error of root, of a
  service or of a verified package stays for 60 seconds.
- Each user can write a message, but only root can read the queue. The shell shows
  the messages of root, of the services and of the user of the session. It discards
  the others.
- The banner shows the words "Not verified" for a native program, also when the
  program is part of the firmware.
- The messages wait while no user is logged in and while the screen is off. With a
  [startup application](../../firmware/startup_application/README.md), they appear
  only if the graphical shell starts, which occurs when the application cannot
  start.

The feature adds 6,608 bytes to the image of the WT32-SC01 and 11,536 bytes to the
image of the WT32-SC01 Plus. It adds 52 and 48 bytes of static RAM (measured on
2026-12-28 with Core f4ae35db and Applications 27556421).

To leave the notifications out, build with `--no-default-features` and the other
default features. `/devices/notifications` does not exist then, and a write fails.

## Language models

The WT32-SC01 Plus enables the `neural-network-language-model` board feature
by default. The classic WT32-SC01 does not: the feature adds about 73 KB of
flash, and its 832 KiB storage partition cannot hold the Story Writer package
(about 565 KB) beside the other packages. Its PSRAM is large enough for the
model. To enable the feature on the classic board, build it with the default
features and the feature:
`mise run build:wt32-sc01-elf -- --features neural-network-language-model`.

The feature adds the states and operators that the Story Writer application
needs to run stories260K
([applications#512](https://github.com/xila-project/applications/issues/512)),
and raises the limit of the `/devices/nn/cpu` loader from 256 KiB to 1 MiB.
See `drivers/shared/NEURAL_NETWORK.md` and decision 0062. The model needs
about 850 KB of RAM while it is open, so it runs only from PSRAM.

The WT32-SC01 Plus storage image seeds Story Writer. Measured on 2026-12-14,
the seeded image used 498 of the 3,056 blocks of 4096 bytes of layout
revision 1, and 344 without Story Writer. Layout revisions 2 and 3 have 992 blocks.

Measured on 2026-12-14 with the pinned Espressif Rust 1.100.0.0 toolchain and
nanoglia 0.4.0, as the sum of the `.text`, `.rodata` and `.data` sections of
the ELF file (`tools/ci/size_report.py`). Core was patched to the head of
core#1247. "Off" and "On" use the default features of the board without and
with `neural-network-language-model`:

| Board | `main` (nanoglia 0.3) | Off | On | On minus off | Application partition |
| --- | --- | --- | --- | --- | --- |
| WT32-SC01 Plus | 2,730,921 | 2,753,621 | 2,821,921 (default) | +68,300 | 4 MiB |
| WT32-SC01 | 2,021,805 | 2,047,305 (default) | 2,120,273 | +72,968 | 3,200 KiB |

Static RAM (`.data` plus `.bss`) grows by 72 bytes on the WT32-SC01 Plus with
the feature and does not change on the WT32-SC01. The loader limit allocates
nothing until an application writes a model.

nanoglia 0.4 also adds flash with the feature off: +25,500 bytes on the
WT32-SC01 and +22,700 bytes on the WT32-SC01 Plus, against `main` with
nanoglia 0.3. Its graph loader is larger, and its new hybrid fully connected
kernel is not gated by a Cargo feature. This cost is accepted for now:
[platforms#510](https://github.com/xila-project/platforms/issues/510).

## Restart after a panic

An Espressif board sends the panic message, waits five seconds and restarts by
software
([decision 0087](../../documentation/decisions/0087-restart-espressif-boards-after-a-panic.md)).
The screen keeps its last frame during the wait. If each start panics, the
board restarts again and again. Connect `espflash` during the wait, or hold
the BOOT button during a reset to enter the download mode.

A build with the `crash` feature saves a report and restarts at once. After
three crashes in a row, it stops until the watchdog resets the board. Without
the `watchdog` feature, it then stays stopped.

The hardware watchdog still resets a board that stops without a panic.

### Find the line of a panic

The release images of the Xtensa boards (`wt32-sc01`, `wt32-sc01-plus`,
`esp32-generic` and `esp32-s3-generic`) hold no source locations
([decision 0115](../../documentation/decisions/0115-release-images-without-panic-locations.md)).
Their panic message has `<redacted>:0:0` in place of the file and the line. The
next line gives the addresses of the calls:

```text
Xila panic: panicked at <redacted>:0:0:
Crash report smoke test
Backtrace: 0x42083e2b 0x420cdc89 0x42086628 0x403789ee
```

1. Get the ELF file of the same build. A development pre-release holds
   `BOARD.elf` for each board. For a commit, the **Boards** workflow run has the
   artifact `elf-BOARD` for `nano-33-ble`, `wt32-sc01` and `wt32-sc01-plus`, for 30
   days. For a local build, use `target/espressif-emulator/BOARD.elf`.
2. Give all addresses to `llvm-addr2line` of LLVM 19 or later:

```sh
llvm-addr2line -pfiaC -e BOARD.elf 0x42083e2b 0x420cdc89 0x42086628 0x403789ee
```

The first address is in the panic handler. The next ones are in the panic
functions of Rust. The first line after them that is not in the Rust library is
the line of the panic, here for `0x42086628`. LLVM can also print warnings about an
`address range table`. They do not change the result.

An ELF file of another build gives wrong lines. Compare the SHA-256 digest of
the ELF file with the one in the image, which is at byte 176 of `BOARD.bin`:

```sh
sha256sum BOARD.elf
od -A n -t x1 -j 176 -N 32 BOARD.bin
```

The line gives the calls on the stack of the panic: the main stack, a Wi-Fi
thread, the second core or a native program. After a panic in an interrupt
handler, one address between the handler and the interrupted function is not in
the ELF file. If the stack is damaged, the line stops at the damage.

A local build and the RISC-V, Cortex-M and desktop builds keep the locations in
the message. To build an Xtensa image as a release, set `XILA_RELEASE_IMAGE=1`.

## Crash reports

The `crash` board feature retains crash reports across a reset
([core#900](https://github.com/xila-project/core/issues/900),
platforms#248): a panic, a watchdog reset or a brownout writes an `XCR1`
report into 4,112 bytes of RTC slow memory, and the next boot imports it
into `/system/crashes` before the login prompt. After ten seconds of
stable uptime the firmware clears the crash-loop guard, and after three
consecutive crashes it stops writing reports. Use the shell `crash`
command (applications#228) to list, show and export reports.

The feature is off by default on every board: flash is the first design
priority, and a default build links no crash code. Measured on
2026-12-12 with the pinned Espressif Rust 1.100.0.0 toolchain against the
same build without the feature: the application image grows by 43,952
bytes on the WT32-SC01 Plus, 44,368 bytes on the ESP32-S3 QEMU board and
47,776 bytes on the WT32-SC01. Static internal RAM (`.data` plus `.bss`)
grows by 352 bytes on the WT32-SC01 Plus, 384 bytes on the ESP32-S3 QEMU
board and 104 bytes on the WT32-SC01. The retained record lives in RTC
slow memory and costs no primary DRAM. Build a board with
`--features crash` to turn it on; the crash smoke test of the ESP32-S3
QEMU board builds this way. Real-time clock memory does not survive
power loss: a power cycle after a crash and before the next boot keeps
no report.

## Console file transfer

The Cargo feature `console_management` adds the `transfer` executable to a
board. A program on the computer then copies files to the board and runs
programs over the serial console
([Core decision 0370](https://github.com/xila-project/core/blob/main/documentation/decisions/0370-share-the-console-protocol.md)).
The feature is off by default. These release files enable it:

| Release files | Reason |
|---|---|
| WT32-SC01 Plus | The package catalog of the website ([decision 0061](../../documentation/decisions/0061-console-file-transfer-in-plus-images.md)) |
| WT32-SC01, ESP32 generic, ESP32-S3 generic, ESP32-C6 generic | The image has no other way to receive a package ([decision 0088](../../documentation/decisions/0088-console-file-transfer-in-releases-without-a-network-path.md)) |

The image with the feature still refuses a transfer until a member of the
`sudo` group enables it on the board:

```text
sudo transfer enable
sudo transfer serve
```

The second command starts one session. The session ends on Control+C or after
60 seconds without a request. `sudo transfer disable` turns the transfer off
again.

A host can ask the board for its name and for the flash layout of its firmware.
The mise tasks set both values from the board directory
([decision 0118](../../documentation/decisions/0118-identify-the-board-and-its-flash-layout.md)).
A direct `cargo build` leaves them out.

The layout is the one for which the firmware was built. The partition table on
the board can be different, because a release update file keeps the old table. A
host must read the table from the flash before it writes.

A program on the computer can also start a session at the login prompt, without
a shell, and sign in there
([Applications decision 0104](https://github.com/xila-project/applications/blob/main/documentation/decisions/0104-sign-in-at-the-login-prompt-with-frames.md)).
A person with access to the USB cable has these possibilities:

- Before the sign-in: read the board name, the versions, the flash layout and the
  language, try a password, and create the first account of a board that has no
  account. A refused password takes one second, and the retry limit of the login
  applies. The limit is in RAM, thus a restart of the board clears it.
- After the sign-in of a member of `sudo`: enable the transfer, then read, write,
  remove and run files as root. Another user can only list and read the files
  that their account can read.

The console shows no login prompt during such a session. The session ends on
Control+C. It also ends after 60 seconds without a request before the sign-in, and
after 10 seconds without a request afterwards.

The Espressif console holds 256 input bytes. A host therefore sends at most
176 file bytes in one frame.

A session reads with the file system permissions of the account that logged in
on the console. It writes, removes and runs programs only when that account is
root or a member of the `sudo` group. On a new file system, the first person at
the console creates the first account, which is a member of that group.

### Install a package without a network

You need the package file (`.xpk`), the public key file of its publisher and
the `xila` command line.

1. Log in on the console of the board.
2. Run `sudo transfer enable` one time.
3. Close the terminal program on the computer. The `xila` command line needs
   the serial port.
4. Copy the two files to the board. Replace `PORT` with the serial port.

   ```sh
   xila device --port PORT push application.xpk /temporary/application.xpk
   xila device --port PORT push publisher.pub /temporary/publisher.pub
   ```

5. Open the console again and install the package:

   ```sh
   sudo package install /temporary/application.xpk --public-key /temporary/publisher.pub
   ```

The board verifies the package signature with the key that you give. It does
not check the file against a registry. Use a key that you got from the
publisher through a channel that you trust. `/temporary` is on the storage
partition, so the partition needs space for the package file and for the
installed application. The firmware empties `/temporary` at each start.

## SSH server

The Cargo feature `secure-shell-server` adds the
[SSH server](https://github.com/xila-project/applications/blob/main/executables/secure_shell_server/README.md)
and its `secure_shell` command. A person then opens a shell on the board over
Wi-Fi with a normal SSH client. The WT32-SC01 Plus, the ESP32-S3 generic board
and the ESP32-C3 generic board offer the feature. It is on by default on the
WT32-SC01 Plus
([decision 0120](../../documentation/decisions/0120-ssh-server-in-the-images-of-the-wt32-sc01-plus.md)),
and off on the other boards.

An image with the feature still refuses each client. An administrator enables
the server on the console, and the setting stays after a restart:

```text
sudo secure_shell enable
sudo secure_shell fingerprint
```

Compare the fingerprint with the one that the client shows at the first
connection. The server accepts Ed25519 keys only, until
`sudo secure_shell enable passwords`. A factory reset removes the host key and
the settings. The feature also enables `terminal-interrupt`, so that Control+C
stops a program of a session.

Know these limits before you enable the server:

- **Passwords.** Three wrong passwords refuse the password login of the account
  over the network for 30 seconds, and more of them for up to 5 minutes. Keys and
  the console continue to work.
- **Processor.** The server runs in the same executor as the other tasks and the
  user interface. The longest step of a sign-in stops them for about 45 ms on the
  ESP32-S3, estimated from the instruction count. A person on the network with
  several addresses can use about half of the processor, without an account.
- **Refused clients.** The server refuses new clients while a person on the
  network starts connections without completing them. With four silent clients,
  the owner was refused 27 times of 436 in a test of the native example, never two
  times in a row. The open sessions and the console continue.
- **Cipher.** The client needs `chacha20-poly1305@openssh.com`. OpenSSH, PuTTY and
  Dropbear have it.
- **Copied storage.** The storage has the host key and the setting. A board with
  a restored or copied storage image thus opens port 22 at its start, with the
  host key of the first board. Run `sudo secure_shell renew-host-key` on each copy.
- **Memory.** The server refuses a client when the heap has no free block of
  24 KB for it. This check covers one new session and not the programs that run in
  it. A program that then uses the remaining heap restarts the board.

Cost of the feature (Rust 1.100.0, `release-embedded`, 2026-12-29):

| Board | Flash (bytes) | Static RAM (bytes) |
|---|---:|---:|
| WT32-SC01 Plus, development release image | +167,408 | +136 |
| ESP32-S3 generic | +153,792 | +176 |
| ESP32-C3 generic | +155,264 | +168 |

The values of the two generic boards include `terminal-interrupt`. With the
feature off, the image of the WT32-SC01 Plus has the same size as before the
feature. The heap use is not measured on a board. In a 32-bit build of the native
example, the server uses 0.8 KB when it is off and 5.2 KB more when it is on. A new
session uses at most 16 KB more until its shell is open, and 21.5 KB with a
pipeline of three programs. The limit of 24 KB comes from these values. One
sign-in uses about 9 KB of the main stack.

On the WT32-SC01 Plus, `secure-shell-post-quantum-key-exchange` adds the key
exchange `mlkem768x25519-sha256`. A sign-in then uses about 32 KB of the main
stack. Nobody has measured the largest use of the other code on this stack. Do
not enable the feature without that measurement.

A WT32-SC01 Plus ran the server on 30 December 2026, with the released image of
that day ([recording](https://github.com/xila-project/platforms/pull/924#issuecomment-8229553777)). The server was off after the installation. An
account of the `sudo` group enabled it. A sign-in with a password, one command
and a copy of 100 KB in each direction worked, one connection at a time. The
setting stayed after a restart. A sign-in with a key, several clients and the
use of the memory are not tested on a board. A slow wireless network makes a
sign-in and a copy slower, or ends the connection.

## Flashing with nanoflash

The board layout and manifest are in this directory. Build the firmware, set `FLASH_PORT`, then run `mise run flash:wt32-sc01`. The default task writes the bootloader, partition table and firmware and preserves storage. To delete all stored files, build the storage image and run `mise run flash:wt32-sc01-erase-storage`.

## Flashing physical boards

The WT32-SC01 and WT32-SC01 Plus use nanoflash. Set `FLASH_PORT`, then run the matching `mise run flash:wt32-sc01` or `mise run flash:wt32-sc01-plus` task. The default task preserves storage while the board keeps the same partition layout. The WT32-SC01 Plus task stops when the board has another storage partition (see the migration from layout revision 1). Run the matching `-erase-storage` task only when you want to delete all stored files.

## CAN

Enable `can` on a WT32-SC01, WT32-SC01 Plus or ESP32-P4X-Function-EV-Board to
mount `/devices/can/can0`. The board starts classic CAN at 500 kbit/s and
reserves the two pins in this table. Where the board mounts GPIO device nodes,
it removes those pins from `/devices/gpio`.

| Board | Transmit | Receive |
|---|---|---|
| WT32-SC01 | IO25 (GPIO 25) | IO26 (GPIO 26) |
| WT32-SC01 Plus | J5 pin 7 (GPIO 14) | J5 pin 8 (GPIO 21) |
| ESP32-P4X-Function-EV-Board | J1 pin 11 (GPIO 21) | J1 pin 12 (GPIO 22) |

The ESP32-P4X-Function-EV-Board has no on-board transceiver, so connect J1
pins 11 and 12 (next to the ADC input on J1 pin 13) to an external 3.3 V
transceiver; pulse-width modulation uses J1 pin 7 (GPIO 23) and avoids pin 11.

For a CAN bus, connect the pins to a transceiver with 3.3 V logic.
For a single-board bench self-test without a transceiver, build with
`can-loopback` and connect transmit to receive with a jumper. This build
selects open-drain transmit and pull-ups at startup, leaves the pin drive
mode unchanged across rate changes, and rejects normal mode at runtime
with `Unsupported`. Without `can-loopback`, transmit stays push-pull and
self-test can still drive a connected transceiver.

Use `SET_CONFIGURATION` to select 125, 250, 500 or 1,000 kbit/s.
Use `SET_MODE` to select normal, listen-only or loopback mode.
Listen-only mode rejects writes. A rate, mode or filter change works
even from bus-off, keeps the acceptance filters across configuration
changes, drains received frames from the hardware FIFO and software
buffer, and resets both error counters to 0 (the listen-only errata sets
the receive counter to 128 on ESP32, ESP32-S2, ESP32-S3 and ESP32-C3).
A restart is expected to halt and drop any in-flight frame already
accepted for transmit;
[platforms#535](https://github.com/xila-project/platforms/issues/535)
tracks the hardware check.
A rejected request leaves the previous settings and filters in use.

Classic remote frames request 0 to 8 bytes and carry no data.
For a loopback test, send a data frame and then a remote frame.
Read both frames. Check the identifier format, identifier, data and
requested length against the transmitted values. See
[the CAN device interface](https://github.com/xila-project/core/blob/04a17ecae8a874ad6b6b8ab6cfe6c7ecef97312f/devices/src/can.rs)
for the frame format and control commands.

## WebAssembly launch limits

The board selects the source limit, linear memory limit, growth allowance
and table element limit when it mounts the runner. See [decision 0043](../../documentation/decisions/0043-bound-webassembly-launch-memory.md)
for the values. The WT32-SC01, WT32-SC01 Plus and ESP32-S3 QEMU boards enable the
`wasm-engine-wamr` Cargo feature by default. The ESP32-C6 QEMU and ESP32-P4 boards keep `wasm-engine-wasmi`, as an opt-in
feature, because the WAMR interpreter profile of the pinned SDK does not build
for riscv32 bare-metal targets (applications#403). The ESP32-C3 boards have no
WebAssembly engine: the C3 has no atomic instructions (`riscv32imc`), and
`wasmi_core` does not compile there because `alloc::sync` is not available.
They run native executables only.
Calculator and Digits on the WT32-SC01 require registered PSRAM. Other Espressif
boards can enable the runner explicitly.

Both engines have the `xila_v1.task_metrics` import. By default it returns
status 3 (unavailable) on the Espressif boards, and the guest continues. The
board feature `wasm-task-metrics` turns the metrics on. With WAMR on the
WT32-SC01 it adds 7,024 bytes to the application image and 136 bytes of static
RAM (measured on 2026-12-13,
[platforms#478](https://github.com/xila-project/platforms/issues/478)).

## Raspberry Pi boards

| Board | Chip | Flash | Console | Checked by |
|---|---|---|---|---|
| [`raspberry-pi-pico-2-w`](raspberry-pi-pico-2-w) | RP2350A | 4 MB | USB CDC-ACM, or UART0 | `mise run release:raspberry-pi-pico-2-w-image` |

The board crate starts Xila with the `drivers/raspberry_pi` runtime drivers.
`mise run release:raspberry-pi-pico-2-w-image` builds the firmware and writes
a UF2 file to `target/release-artifacts/`. With the board in the USB boot
mode, `mise run flash:raspberry-pi-pico-2-w` writes it with nanoflash over
PICOBOOT. The board README gives all the flashing methods. Continuous integration builds the board in the
`raspberry-pi-boards` job, which is advisory: no board has started the
firmware yet.
