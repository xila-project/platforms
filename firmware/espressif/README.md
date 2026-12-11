# Espressif firmware

The board crates select the Cargo features for this shared firmware.

`network-settings` includes the Network tab when `graphics` includes Settings.
Enable it on boards that provide network interfaces. The WT32-SC01 Plus
enables it. The classic WT32-SC01 leaves it off.

`storage-format` includes the native `format` command. It can format a block
device that the firmware registers. The WT32-SC01 Plus enables it for its
microSD card.

`speaker` mounts PCM playback over I2S at `/devices/audio/playback`. It needs
an ESP32-S3. The WT32-SC01 Plus enables it through its default `speaker`
feature. The first open reserves memory for playback. The driver returns
this memory after the last stream closes and the queued audio plays.

`package-slh-dsa-sha2-128s` lets the package installer verify packages signed
with the Ed25519 plus SLH-DSA-SHA2-128s hybrid suite. It enables
`package-installer`. Without it, the installer accepts only Ed25519 package
signatures. No board enables it by default: the hybrid check adds about 18 KiB
of flash memory and about 17.6 KiB of main stack on the classic WT32-SC01, and
the WT32-SC01 Plus main stack has probably no room for it (see
[package_manager#123](https://github.com/xila-project/package_manager/issues/123)).
To build a board with it, add `--features firmware/package-slh-dsa-sha2-128s`.

`watchdog` enables the executor supervisor and mounts the read-only
`/devices/watchdog` status node. Each board crate selects its timeout.
The ESP32-P4 board leaves the feature off by default. The other Espressif
boards enable it by default. Use `--no-default-features` on the board crate
and select any other features you need to omit the watchdog.

The timer group watchdog has no hardware debug-halt pause setting. Espressif
OpenOCD [disables the timer group watchdogs at breakpoints][debug-watchdog].
OpenOCD leaves the watchdogs disabled when execution resumes. Reset the board
to restore supervision. If the debugger leaves the watchdogs running, use
firmware with `watchdog` off.

[debug-watchdog]: https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/system/wdts.html#jtag-watchdogs

## Design decisions

- [0040. Task and executor activity metrics in native and embedded examples](../../documentation/decisions/0040-executor-activity-metrics.md)
- [0042. Use a hardware watchdog on each embedded board](../../documentation/decisions/0042-watchdogs-on-embedded-boards.md)
- [0051. Allocate speaker DMA on demand](../../documentation/decisions/0051-speaker-dma-on-demand.md)
- [0053. Use reclaimed bootloader SRAM for the Espressif heap](../../documentation/decisions/0053-reclaim-bootloader-ram.md)

## Serial Wi-Fi provisioning

On the WT32-SC01 Plus, build with `mise run build:wt32-sc01-plus-elf -- --features improv`.
The feature is off by default. To enable it on a build that includes it, create
an empty `/configuration/system/improv-serial` file owned by root with mode
`600`, then restart the board. A trusted seed image can install the file
before the first boot. Remove the file and restart the board to disable the
service. While the switch is on, a serial client can provision Wi-Fi without
a shell account.

The service supports network scanning and open or WPA2 Personal networks.
The station driver saves the network after a successful connection.
The existing serial terminal remains available on the same port.

### Hardware test procedure

1. Boot a build with `improv` and no switch file. Verify that a serial Improv
   client finds no service and that the terminal accepts normal commands.
2. Install the switch file and restart. Connect an Improv serial client to
   the board at 115200 baud. Check that the client reads device information
   and lists networks.
3. Enter an incorrect password for a test network. Verify that provisioning
   reports a failure. Enter the correct password and verify that the client
   reports success.
4. Disconnect the client and log in over the serial terminal. Verify that
   the board has a network address. Remove the switch file and restart.
   Verify that the board reconnects and the Improv service is off.

See the [serial provisioning decision](../../documentation/decisions/0045-opt-in-improv-on-the-serial-console.md)
and the [Improv serial specification](https://www.improv-wifi.com/serial/).
