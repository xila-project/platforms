# Espressif firmware

The board crates select the Cargo features for this shared firmware.

A board enables `analog-input` to mount the ADC controller it supplies at
`/devices/adc/main`. See [decision 0067](../../documentation/decisions/0067-esp32-p4-entropy.md)
for the ESP32-P4 feature selection.

## Shell and graphics features

The serial console always has a command-line shell. The default `shell` group
enables all of these features:

| Feature | Behavior |
|---|---|
| `shell-line-editing` | Edit and redraw the current command line. |
| `shell-completion` | Complete command names and paths with Tab. Enables `shell-line-editing`. |
| `shell-history` | Recall commands from the current session. Enables `shell-line-editing`. |
| `shell-process-control` | Add the `processes` and `stop` commands. |

Set `default-features = false` on the firmware dependency to omit the `shell`
group. List the shell features that the board needs.

The feature `account-commands` adds the `passwd`, `id` and `groups` commands. It
is not in the `shell` group. The WT32-SC01 and the WT32-SC01 Plus enable it.

The `graphics` group enables all of these features:

| Feature | Behavior |
|---|---|
| `activity` | Mount Activity. |
| `application-failures` | Show a dialog when an application that the desk started fails. |
| `file-actions` | Rename, delete, copy and move in File Manager. |
| `file-manager` | Mount File Manager. |
| `settings` | Mount Settings. |
| `terminal` | Mount Terminal and its command-line shell entry. |
| `graphical-shell` | Mount the graphical login and desktop shell. |
| `boot-splash` | Show the boot animation. |
| `wasm-graphics` | Provide graphics imports when a WebAssembly engine is enabled. |

To select graphics features individually, replace `graphics` in the firmware
dependency with the features the board needs. Each enables
`graphical-runtime`, which starts the display and restores its saved
appearance. The `display` feature alone shows a touch test. A board can run a
configured startup application on the display without `graphical-shell`.
Use `session::for_display` to select the console and the available graphical
shell session for a board with a screen.

When you omit an application, remove shortcuts and startup configuration
entries that refer to it from the board's seed profile.

## Packaged services

Enable the board feature `services` to start programs before login.
The feature is off by default. It enables `xila/services` and the Espressif
`service-guard`. It does not select a WebAssembly runtime or a radio.

A board with `package-installer` also gets `package-services` of the installer.
`package install --allow-services` then installs the services of a package
([Applications decision 0064](https://github.com/xila-project/applications/blob/main/documentation/decisions/0064-install-package-services-on-approval.md)).

With `log-ring`, the messages of the services go to the log: read them with the
`log` command. Without it, they go to the console.

The services of each package run as their own user, which is not root
([Core decision 0410](https://github.com/xila-project/core/blob/main/documentation/decisions/0410-run-each-packaged-service-as-its-own-user.md)).
Their home is `/users/service.<package identifier>`. The supervisor creates it
at the first start. For the file `sensor.json` below, the home is
`/users/service.sensor`.

Only root must be able to write the service file, the program and the
directories in the program path. Do not use symbolic links in that path. All
users must be able to execute the program.

A service can use the device nodes that all users can open, for example the
buses and the sensors. It cannot use the power device. It can open the devices in
`/devices/network`, for example the HTTP, HTTPS, MQTT and TCP clients, only if a
service file of the package has the network right `connect`
([Core decision 0429](https://github.com/xila-project/core/blob/main/documentation/decisions/0429-refuse-the-network-devices-to-services-without-the-right.md)).
The other values of `network` limit only the socket calls of a native program.
**A native program can still take full control of the board**, because Xila has
no memory protection.

For example, after installing a program at `/applications/executables/sensor`,
place the following file at `/system/services/sensor.json` and run `reboot`.

```json
{
  "executable": "/applications/executables/sensor",
  "restart": "on_failure",
  "network": ["connect", "resolve"]
}
```

The supervisor accepts up to eight files of at most 512 bytes each at boot.
Standard input is `/devices/standard_io/null`. Output and errors go to the
console. See the
[Core service file format](https://github.com/xila-project/core/blob/main/subsystems/services/README.md).

Wi-Fi connects after the services start. Until then, a connection fails at once.
A service must retry the connection itself and must not end. With `on_failure`,
the supervisor restarts a service at most 5 times, after 1, 2, 4, 8 and 16
seconds, then leaves it stopped until the next boot. A service that ends on a
failed connection thus stops after about 31 seconds without a network. With
`always`, the supervisor restarts the service without a limit, after at most 300
seconds
([Core decision 0406](https://github.com/xila-project/core/blob/main/documentation/decisions/0406-restart-an-always-service-without-a-limit.md)).

A service must end within 5 seconds after the termination signal. Otherwise
`reboot` fails and the board needs a power cycle.

The board counts the starts of the services. After 3 starts that no stable run
follows, it skips all packaged services. With `crash` on, the limit is 2 starts,
because the third panic in a row stops the board. After 10 minutes of uptime,
the board clears the count. If it skipped the services, it then starts them and
begins a new count. The guard works with crash reports on or off.

To recover, log in, correct or remove the faulty files in `/system/services` and
run `reboot`. The board writes one warning to the console for each skip. Later,
run `log` to read it, if newer lines did not replace it. The screen does not
show it.

The count stays after a panic, a watchdog reset, a brownout that the chip
reports as a system brownout and a reset from the USB Serial/JTAG controller,
for example after flashing. `reboot` and a power-up clear it. On the ESP32-S3
and the ESP32-C3, the chip can report a brownout as a power-up. This clears the
count, so the guard cannot stop a service that causes such a brownout.

The guard does not help when a service blocks the console without a reset: a
power cycle starts the service again. A faulty service gets new starts after
each 10 minutes of uptime. A service that resets the board after more than 10
minutes restarts it without end. The console is usable in each period.

## Other features

`gpio` adds `firmware::pins`, the step that mounts the GPIO device nodes of a board at
`/devices/gpio/pin<number>`. Without it, the firmware has no GPIO code. The WT32-SC01 and WT32-SC01 Plus enable it.

`network-settings` includes the Network tab when `settings` is enabled.
Enable it on boards that provide network interfaces. The WT32-SC01 Plus
enables it. The classic WT32-SC01 leaves it off.

`multicast-dns` starts the Core multicast DNS responder, so the board answers
queries for `<host name>.local` on its Wi-Fi interface
([platforms#382](https://github.com/xila-project/platforms/issues/382), Core
decision 0349). It needs `wifi` and adds no code when it is off. The host name
comes from `/configuration/system/multicast_dns.json`; without the file, the
board answers as `xila-` followed by six hexadecimal digits of its Wi-Fi MAC
address. The WT32-SC01 Plus enables the feature by default, and the classic
WT32-SC01 enables it with its `wifi` feature: its Wi-Fi build still leaves
889,008 bytes free in the firmware partition with the responder on.

`long-poll-log` names each task that holds its executor for more than 5 ms in
one poll ([platforms#591](https://github.com/xila-project/platforms/issues/591)).
Every 100 ms, a task reads the task metrics of Core and logs a warning for each
new longest poll. A shorter poll of the same task does not appear. The feature
is off by default. The `debug-log` feature of the WT32-SC01 and WT32-SC01 Plus
enables it.

`power-management` enables the sleep policy and statistics commands on
`/devices/power`. The WT32-SC01 Plus enables this feature by default.

`screen-idle` dims and turns off the display after inactivity. If `settings`
is also enabled, it adds the timeout controls to the Appearance section.

`terminal-interrupt` stops the foreground command at Control+C on the serial
console. With `terminal`, it also adds a Stop button to the Terminal
application. Both WT32-SC01 boards enable it. See
[Control+C at the console](../../examples/boards/README.md#controlc-at-the-console).

`first-boot-assistant` adds a skippable assistant to the graphical login. It
opens at the login of an account in the `sudo` group until the user closes it once,
so first after the creation of the first account. It has a time zone step and,
with `network-settings` and a Wi-Fi interface, a Wi-Fi step. It needs
`graphical-shell`. Both WT32-SC01 boards enable it.

`notifications` mounts the queue `/devices/notifications` and adds the banner of
the graphical shell that shows its messages. It needs `graphical-shell`. Both
WT32-SC01 boards enable it
([limits](../../examples/boards/README.md#notifications)).

`wasm-task-metrics` gives the task metrics to WebAssembly guests through the
`xila_v1.task_metrics` import, with either engine
([platforms#478](https://github.com/xila-project/platforms/issues/478)). Without
it, the import returns status 3 (unavailable) and the guest continues. No board
enables it by default.

`storage-format` includes the native `format` command. It can format a block
device that the firmware registers. The WT32-SC01 Plus enables it for its
microSD card.

`speaker` mounts PCM playback over I2S at `/devices/audio/playback`. It needs
an ESP32-S3. The WT32-SC01 Plus enables it through its default `speaker`
feature. The driver reserves 8,288 bytes of internal memory for the DMA when
a started stream has audio queued, and returns them when no started stream
has audio left to play. An open stream that plays nothing holds no DMA memory.

`i2s` mounts an I2S transmitter of the board as a raw I2S node at
`/devices/i2s/<name>` (Core record 0376). It needs an ESP32-S3. A board
passes the I2S controller to `speaker` or to `i2s`, not to both. The node
reserves its DMA buffer and eight descriptors in internal memory at `START`
and frees them at `STOP` and at close. The buffer size must be a multiple of
192 bytes from 768 to 32,640, so that each descriptor holds whole frames of
every supported size.
The WT32-SC01 Plus uses an 8,064-byte buffer.

`i2s-board-test` starts a test of the node at each boot, after the mount.
For each frame format, it plays a triangle tone, pauses to cause an
underrun, and plays again, then logs the sample rate that the DMA consumed,
the underrun counter and a verdict. It enables `i2s` and the
`i2s-diagnostics` feature of `drivers_espressif`. It exists only for
hardware tests: build without it after the test. The README of the
WT32-SC01 Plus board gives the procedure.

`i2s-diagnostics` is a feature of `drivers_espressif` that `i2s-board-test`
enables. It counts the starts and the stops of the I2S transmitter and
sorts each stop by the full descriptors that the DMA still owned. The board
test logs these counters to show why the transmitter stopped. The driver
compiles no counter code when the feature is off.

`package-updates` adds `package list --upgradable` and `package upgrade --all`
([platforms#613](https://github.com/xila-project/platforms/issues/613)). It
enables `package-installer`. The WT32-SC01 Plus and the ESP32-S3 generic board
enable it by default. It adds 6 KiB of flash memory and 16 bytes of static RAM.

`package-slh-dsa-sha2-128s` lets the package installer verify packages signed
with the Ed25519 plus SLH-DSA-SHA2-128s hybrid suite. It enables
`package-installer`. Without it, the installer accepts only Ed25519 signatures,
so it cannot read the official registry. The WT32-SC01 and WT32-SC01 Plus enable
it by default
([decision 0063](../../documentation/decisions/0063-verify-hybrid-signatures-on-wt32-boards.md)).
It adds 8,640 bytes of flash memory on the WT32-SC01 and 12,912 bytes on the
WT32-SC01 Plus. It adds no static data. The SLH-DSA check needs a 19,904-byte
stack frame
([package_manager#145](https://github.com/xila-project/package_manager/issues/145)).

`heap-statistics` reports the free bytes, the largest free block and the number
of free blocks of each heap region in System activity
([platforms#593](https://github.com/xila-project/platforms/issues/593)). The
WT32-SC01 and WT32-SC01 Plus enable it by default. It adds no static data.

`tcp_client_device` enables Wi-Fi and mounts `/devices/network/tcp_client`
when the network starts. Each opening permits one outgoing plain TCP
connection. Only root and the group `network.clients` can read and write the
node (mode `0660`). They can reach any host and port. The device does not support TLS.
See [Core decision 0399](https://github.com/xila-project/core/blob/main/documentation/decisions/0399-add-a-tcp-client-device.md).

`mqtt` mounts the MQTT client device at `/devices/network/mqtt_client`. It
needs `wifi`. Each opening of the device is one MQTT session. Every account can
read and write `/devices/network/mqtt_client`, as for the HTTP client. A packaged
service needs the network right `connect`. The network rights of other programs
do not apply to device nodes. The [frame
layouts](https://github.com/xila-project/core/blob/main/devices/src/mqtt.rs)
and the
[limits](https://github.com/xila-project/core/blob/main/subsystems/network/src/mqtt.rs)
are in Core. The WT32-SC01 Plus builds of 2026-12-16 measured 44,648 extra
bytes of flash memory without TLS, 47,336 extra bytes with TLS and 72 extra
bytes of static RAM with either configuration ([Core
#1278](https://github.com/xila-project/core/pull/1278)).

A session allocates its memory when it starts. An idle plain TCP session holds
about 7.2 KiB of heap. The largest case, with queued messages and commands, is
about 12.5 KiB. A TLS session holds the same, without the TCP socket buffers,
plus one TLS slot of about 28 KiB.

The device connects over TLS only when the `transport_layer_security` feature is
on and the firmware has a trust store publisher key. TLS needs synchronized
network time. Before the first synchronization, a TLS session ends with the
error `InvalidState`. The MQTT device shares the TLS slots of the HTTPS client
(two on the WT32-SC01 Plus). A TLS MQTT session keeps its slot while it is
open. Two long TLS MQTT sessions block every HTTPS request until one session
ends.

A session with a keep-alive time ends with `ConnectionReset` when the broker
sends no TCP segment for one and a half times that time. This finds a lost
network. The device sends TCP probes, so a quiet session with a connected broker
stays open. The program must open the device again to connect. A keep-alive time
of zero sets no limit.

`watchdog` enables the executor supervisor and mounts the read-only
`/devices/watchdog` status node. Each board crate selects its timeout.
The ESP32-P4 board leaves the feature off by default. The other Espressif
boards enable it by default. Use `--no-default-features` on the board crate
and select any other features you need to omit the watchdog.

A panic does not wait for the watchdog: `panic::restart` sends the message,
waits five seconds and restarts the chip
([decision 0087](../../documentation/decisions/0087-restart-espressif-boards-after-a-panic.md)).
On the Xtensa chips, the message ends with the addresses of the calls
([decision 0115](../../documentation/decisions/0115-release-images-without-panic-locations.md)).

The timer group watchdog has no hardware debug-halt pause setting. Espressif
OpenOCD [disables the timer group watchdogs at breakpoints][debug-watchdog].
OpenOCD leaves the watchdogs disabled when execution resumes. Reset the board
to restore supervision. If the debugger leaves the watchdogs running, use
firmware with `watchdog` off.

[debug-watchdog]: https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/system/wdts.html#jtag-watchdogs

## Stack frame check

The executor polls every task on the main stack. A large stack frame can
overflow it and stop the board at boot. CI fails the WT32-SC01 and WT32-SC01
Plus builds when a function has a frame above a quarter of the main stack. To
run the check after a build:

```sh
mise run build:wt32-sc01-plus-elf
mise -E ci run ci:stack-frames wt32-sc01-plus
```

The report lists the frames above the limit and the largest frames. To remove
a `TOO LARGE` result, build the large value in its heap allocation, or keep
the function that holds it out of line.

If the frame must stay, open an issue and add an entry to
`tools/ci/stack_frames.toml`:

```toml
[[allow]]
boards = ["wt32-sc01-plus"]
function = "module::function" # A part of the name that the report prints.
maximum_bytes = 16384
issue = "https://github.com/xila-project/platforms/issues/NUMBER"
reason = "Why the frame stays."
```

A `Dynamic frame, not checked` line names a function whose frame size the
script cannot read, such as a C function with a variable length array. It does
not fail the check. A new line after a toolchain update can also mean that the
script must learn a new instruction sequence.

A `GREW` result means that the frame of an entry is now above `maximum_bytes`.
Reduce the frame, or raise `maximum_bytes` and update the reason. Remove an
entry when the report says that no frame matches it.

## Design decisions

- [0040. Task and executor activity metrics in native and embedded examples](../../documentation/decisions/0040-executor-activity-metrics.md)
- [0047. Measure the main stack high-water mark at run time](../../documentation/decisions/0047-main-stack-measurement.md)
- [0042. Use a hardware watchdog on each embedded board](../../documentation/decisions/0042-watchdogs-on-embedded-boards.md)
- 0051. Allocate speaker DMA on demand (superseded by 0060; see the index)
- [0053. Use reclaimed bootloader SRAM for the Espressif heap](../../documentation/decisions/0053-reclaim-bootloader-ram.md)
- [0056. Limit the stack frame of each WT32 firmware function](../../documentation/decisions/0056-boot-stack-frame-limit.md)
- [0060. Run the speaker DMA only while a stream has queued audio](../../documentation/decisions/0060-speaker-dma-while-audio-is-queued.md)
- [0063. Verify hybrid package signatures on the WT32 boards](../../documentation/decisions/0063-verify-hybrid-signatures-on-wt32-boards.md)
- [0071. Answer multicast DNS queries on the WT32-SC01 Plus, the classic WT32-SC01 Wi-Fi build and the native host](../../documentation/decisions/0071-answer-multicast-dns-on-network-boards.md)
- [0086. Keep the switch tables and merged constants of Espressif boards in flash](../../documentation/decisions/0086-keep-constants-of-espressif-boards-in-flash.md)
- [0087. Restart the Espressif boards by software after a panic](../../documentation/decisions/0087-restart-espressif-boards-after-a-panic.md)
- [0095. Guard packaged services after a reset](../../documentation/decisions/0095-guard-packaged-services-after-a-reset.md)
- [0104. Share the startup steps of the headless Cortex-M boards](../../documentation/decisions/0104-share-the-startup-of-the-cortex-m-boards.md)
- [0127. Start a product from its declaration](../../documentation/decisions/0127-start-a-product-from-its-declaration.md)
- [0123. Run the performance code of Wi-Fi from the flash](../../documentation/decisions/0123-run-the-wifi-performance-code-from-the-flash.md)
- [0124. Keep the strings of the Wi-Fi driver log out of the image](../../documentation/decisions/0124-keep-the-wifi-log-strings-out-of-the-image.md)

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
