# WT32-SC01 Plus

## Wi-Fi

The board starts its ESP32-S3 station in 2.4 GHz mode and exposes
`/devices/network/wlan0`. It can scan and associate with open and WPA2 Personal
networks. The Settings Wi-Fi panel can turn the radio on and off, scan, connect
and disconnect when the graphical firmware includes Settings. Core owns
Ethernet frame processing, IP addressing and DNS. The board selects the
firmware `network-settings` feature to include the Settings Network tab.

## SSH server

The default feature `secure-shell-server` adds the server and its `secure_shell`
command. The server is off until an administrator runs
`sudo secure_shell enable`. Passwords are off separately. See the
[SSH server](../README.md#ssh-server) for its cost and its limits.

The feature `secure-shell-post-quantum-key-exchange` adds the key exchange
`mlkem768x25519-sha256`. It is off by default. A sign-in then uses about 32 KB
of the main stack, which has 58,024 bytes. Nobody has measured the largest use
of the other code on this stack. Do not enable the feature without that
measurement.

## Linked C programs

Build with `native-linked` to mount `c_demo` and `hexdump` under
`/applications/executables`. Put the pinned Xtensa GCC tools on `PATH`
before building the SDK. See the [SDK requirements](../README.md#linked-c-programs).
On layout revision 1, the `native-linked` release build left 41,760 bytes free
in the 4 MiB factory partition (about 1 %). Each firmware slot of layout
revision 3 has 5.5 MiB, 1.5 MiB more.

```sh
export XILA_SDK_DIRECTORY="$(mise run --quiet setup:native-sdk xtensa-esp32s3-elf)"
mise run build:wt32-sc01-plus -- --features native-linked
```
## Speaker output

The default `speaker` Cargo feature mounts `/devices/audio/playback`. To
build without speaker playback, disable the default features and name the
other defaults:

```sh
mise run build:wt32-sc01-plus -- --no-default-features --features first-boot-assistant,keyboard-azerty,keyboard-qwertz,log-ring,latin-glyphs,multicast-dns,neural-network-language-model,notifications,package-installer,package-slh-dsa-sha2-128s,power-management,screen-idle,storage-format,terminal-interrupt,time-zone-names-all,transport_layer_security,watchdog,wasm-engine-wamr
```

The NS4168 mono amplifier drives the two-pin speaker connector. Connect a
4-ohm speaker rated for at least 2.5 W across SPK+ and SPK-. Both terminals
are driven. Keep both isolated from ground. The amplifier delivers a typical
2.5 W into 4 ohms at 5 V and 10% total harmonic distortion plus noise.
[NS4168 datasheet, electrical characteristics](https://pdf.data.kynix.com/r/datasheets/04aba3168248e67c38dd0a24fbd44cbd.pdf)

| Signal | Connection |
| --- | --- |
| Word select (LRCK) | GPIO 35 |
| Bit clock (BCLK) | GPIO 36 |
| Data out (DOUT) | GPIO 37 |
| Amplifier enable and channel select (CTRL) | R9 pulls CTRL to 3.3 V |

The board has no amplifier enable or mute GPIO. The schematic and both pin
tables give the same I2S assignments.
[Wireless-Tag datasheet V1.9, table 7 and AUDIO schematic](https://img03.71360.com/w3/77q677/20241031/bf724a7a164740edb1896e09c5ea50d5.pdf)
[ESPBoards pin table](https://www.espboards.dev/esp32/wt32-sc01-plus/)

Open `/devices/audio/playback` to write 48 kHz stereo PCM as interleaved
little-endian 32-bit floating-point samples. Each open stream starts paused
at 100% volume. Start the stream before draining it. Stop pauses mixing and
retains the stream's queued samples. Samples already in the DMA buffer can
still play for up to 43 ms. Set volume from 0 to 100%. The driver averages
the mixed channels and sends the same signed 16-bit sample in both Philips
I2S slots.

The eight DMA descriptors hold 42.7 ms of audio, and the refill task shares
the single-core executor with the graphics loop, so a slow LVGL frame can
outlast the buffer. A DMA underrun is then recovered: the driver stops the
transfer, refills the DMA buffer with silence plus the next mixed block,
restarts the DMA and counts the underrun. Read the count with the
`GET_UNDERRUNS` control command of kind `b'A'`, number `0x08`, which returns
a `u32`; an underrun is also logged at most once per second. Each extra
descriptor would cost 1036 bytes of internal SRAM for 5.3 ms more, and
covering the measured 130 ms worst-case frame would take 25 descriptors
(25.3 KiB, against 8.1 KiB today), so underruns are recovered in software
instead of enlarging the buffer. Only a failure that a restart cannot fix,
such as a restart that fails eight times in a row or a mixer error, makes
the device report `DeviceUnavailable` until reboot.

### Tone smoke test

1. Connect the speaker with the board powered off. Flash the Plus firmware
   using the [WT32-SC01 Plus build and flash steps](../README.md#build-and-flash-the-wt32-sc01-plus-firmware).
2. Boot with the full Plus storage image, which includes Synth. Sign in on
   the console. On an existing installation with the Xila package repository
   and a network connection, install Synth with `sudo package install dev.xila.synth`.
3. Run these commands in the Xila shell.

   ```text
   ls /devices/audio
   /applications/executables/wasm /applications/bundles/dev.xila.synth/executables/synth.wasm
   ```

4. Check that `ls` lists `playback` and that Synth shows **Audio ready**.
   Select **Sine**, lower the volume, then hold a note. Listen for a tone.
   Release the note and check that playback returns to silence.
5. Change the volume and play the same note again. Close Synth, run the
   command again, and check that a new stream plays.

## Raw I2S output

The `i2s` Cargo feature mounts the amplifier pins as the I2S node
`/devices/i2s/amplifier` (kind `b'I'`, Core record 0376). The node gives the
I2S controller to one application, which configures the stream and writes
whole frames. The `speaker` and `i2s` features use the same I2S controller,
so they exclude each other. Disable the default features, name the other
defaults and add `i2s`:

```sh
mise run build:wt32-sc01-plus -- --no-default-features --features first-boot-assistant,keyboard-azerty,keyboard-qwertz,log-ring,latin-glyphs,multicast-dns,neural-network-language-model,notifications,package-installer,package-slh-dsa-sha2-128s,power-management,screen-idle,storage-format,terminal-interrupt,time-zone-names-all,transport_layer_security,watchdog,wasm-engine-wamr,i2s
```

The node supports transmit only, in the controller role, with the Philips,
left-justified, PCM short and PCM long standards. The sample rate goes from
8 kHz to 192 kHz, with 8, 16, 24 or 32-bit samples and up to 8 channels.
The frame on the wire (slot bits times slots, with two slots for one
channel) must divide 256 bits and be at most 64 bits, so that the bit clock
is exact: for example 8-bit slots with up to 8 channels, 16-bit slots with
1, 2 or 4 channels, and 32-bit slots with 1 or 2 channels.
`SET_CONFIGURATION` returns `Unsupported` for other frames. 24-bit samples
need 32-bit slots (`slot_bits` 32). The default configuration is 48 kHz,
16-bit stereo, Philips. The NS4168 reads the left slot when R9 pulls CTRL
high.

`START` reserves an 8,064-byte DMA buffer with eight 1,008-byte descriptors
in internal SRAM: 42 ms of 48 kHz 16-bit stereo, 21 ms of 8-byte frames.
1,008 bytes hold whole frames of every supported size, so the output
restarts at the start of a frame after an underrun. `STOP` and close free
it. A write before `START` fails with `InvalidState`. The output starts when
the writes have filled four descriptors. When the application does not
refill the buffer in time, the output stops and the underrun counter of
`GET_STATUS` increases. The node keeps the samples that it did not send. If
full descriptors wait when the output stops, they start again without
another call; otherwise the output starts again when four descriptors are
full. To play the last samples, write at least 8,064 bytes of silence after
them, in whole frames. Receive is not supported
([platforms#521](https://github.com/xila-project/platforms/issues/521)).

### Board test of the I2S node

The `i2s-board-test` feature (it enables `i2s`) starts a test at each boot,
after the node is mounted. For each frame format, the test plays a triangle
tone of about 440 Hz at 48 kHz for 1.5 seconds, pauses for 200 ms, which
causes an underrun, and plays 1.5 seconds more. It writes 1,024 bytes at a
time, in whole frames. When the ring is full, the node returns `WouldBlock`,
and the test waits for write readiness, as an application does with `poll`.
A wait of more than 500 ms fails the format. It then logs the sample rate
that the DMA consumed, the underrun counter, the result of a second `START`
and a verdict. It also checks
that 3 channels return `Unsupported`. The formats are 16-bit stereo, 24-bit
stereo in 32-bit slots, 32-bit stereo and 8-bit with 8 channels. The test
starts 10 seconds after the mount and then takes about 30 seconds.

1. Connect the speaker with the board powered off.
2. Build the firmware:

   ```sh
   mise run build:wt32-sc01-plus-application -- --no-default-features \
     --features latin-glyphs,package-installer,storage-format,time-zone-names-all,wasm-engine-wamr,watchdog,i2s-board-test
   ```

3. Flash it. Do not use `mise run flash:wt32-sc01-plus`, because that task
   builds the default features again.

   ```sh
   export FLASH_PORT=/dev/ttyACM0
   nanoflash flash --board examples/boards/wt32-sc01-plus/manifest.toml --port "$FLASH_PORT"
   ```

4. Open the console, which resets the board:

   ```sh
   mise run run:espflash -- monitor --chip esp32s3 --port "$FLASH_PORT"
   ```

5. Listen to the first three tones. Each tone must have the same pitch before
   and after the pause, with no noise after it. Noise after the pause shows a
   restart inside a frame. The NS4168 does not read 8 channels correctly, so
   only the log of the fourth format counts.
6. Read the log. Each format logs `PASS` when the rate is within 1 % of
   48,000 Hz, the underrun counter is exactly 1 and the second `START` returns
   `ResourceBusy`. A failed step logs `FAIL` with the step and the error. The
   last line starts with `I2S board test: done, 5 of 5 checks pass`. The log
   cannot detect a restart inside a frame, so step 5 is still necessary.
   Once the login prompt appears, the console leaves out informational
   messages and limits warnings and errors to a few per second. The test
   logs its results and the waits of each half as warnings, and its failures
   as errors, so they stay visible. It logs the lines of a format after the
   stream stops, 1.1 seconds apart. The line of each half gives the waits
   for readiness and the longest wait, then the driver counters (feature
   `i2s-diagnostics` of `drivers_espressif`): the DMA starts, the failed
   starts, the stops with an empty ring, the stops with descriptors that the
   CPU had filled but the DMA did not send and their bytes, and the
   `TX_IDLE` reads that were clear again 64 microseconds later (`idle`). The test starts 10
   seconds after the mount, so that the boot does not hold the executor
   during the test. A second task sleeps for 1 ms in a loop and logs a
   `heartbeat` warning every 5 seconds with the longest delay of these
   sleeps. The writer and the driver task that signals free space run on
   the same executor: a delay longer than six descriptor periods (31.5 ms
   for 16-bit stereo, 15.75 ms for 8-byte frames) can cause an underrun.
   No heartbeat shows that the executor or the timers stopped. The
   `watchdog` feature resets the board when the executor stops, and the next
   boot logs the reset reason. The rate counts the gaps after underruns, so
   each underrun lowers it.

Build without `i2s-board-test` after the test.

## USB console and human interface emulation

The USB-C port is wired to the chip's USB pins (D- on GPIO 19, D+ on GPIO 20),
with no USB to UART bridge. The ESP32-S3 has one USB PHY, shared by the USB
Serial/JTAG controller and the USB OTG controller, so the firmware uses one of
them:

- Default build: the console, the logger and panic messages use the USB
  Serial/JTAG controller, which the host sees as `303a:1001`. espflash can
  reset the board into download mode over this controller.
- With the `usb-serial` feature: the PHY is given to the USB OTG controller,
  and the console runs over a CDC-ACM interface (`1209:0001`, product
  `Xila USB console`).
- With the `usb-human-interface` feature: the PHY is given to the USB OTG
  controller, and one composite USB device carries both the console (CDC-ACM)
  and the human interface emulation (HID). The feature includes `usb-serial`.
  The device then acts as a USB keyboard, media remote, mouse and system
  control toward the computer it is plugged into, and applications drive it
  through `/devices/human_interface/emulation`.

The `usb-device-status` feature adds a node at `/devices/usb/usb0` that gives
the status of the bus. It includes `usb-serial`.

All these features are off by default: the default firmware keeps the USB
Serial/JTAG console. The instructions below to enter download mode and to
return to the default firmware apply to all of them.

Build as usual, with the feature:

```sh
mise trust
mise run build:wt32-sc01-plus -- --features usb-serial
mise run build:wt32-sc01-plus -- --features usb-human-interface
```

Or build the firmware ELF only (as CI does):

```sh
mise run check:wt32-sc01-plus-usb-serial
mise run check:wt32-sc01-plus-usb-human-interface
```

The USB Serial/JTAG controller cannot reset the board into download mode
while this firmware runs. To enter download mode, hold BOOT, press and release
RESET, then release BOOT.

Set `FLASH_PORT` to the port that appears in download mode. The task builds
the application image of the feature. It writes the bootloader, the partition
table and the application image. It does not write the `storage` partition, and it
stops as the default task does when the board has another partition table.

```sh
export FLASH_PORT=/dev/ttyACM0
mise run flash:wt32-sc01-plus-usb-serial
mise run flash:wt32-sc01-plus-usb-human-interface
```

Writing the merged `wt32-sc01-plus-flash.bin` at offset zero replaces the
`storage` partition. To restore the default firmware, enter download mode
with BOOT and RESET, then run `mise run flash:wt32-sc01-plus`. The USB
Serial/JTAG controller can reset the board again and the host sees
`303a:1001`.

The USB identifiers are the test pair of pid.codes (`1209:0001`), the same as
the Nordic USB console, with manufacturer `Xila`. The product is
`Xila USB console` with `usb-serial` and `Xila USB console and human interface`
with `usb-human-interface`.

Limits of both features:

- The console transmits only while the host asserts DTR on the CDC-ACM port,
  that is, while a terminal program has the port open. Output queued before that
  is sent when the port opens.
- USB OTG owns the physical layer while the feature is on. The panic handler
  depends on the `crash` Cargo feature, which is off by default:
  - With `crash`, it saves the report and resets without writing to USB
    Serial/JTAG. After startup, use `crash show latest` to read the report.
  - Without `crash`, it takes the physical layer back, writes the panic message
    to USB Serial/JTAG and restarts the board after five seconds. It saves no
    report, and the image has no `crash` command. Read the message with a
    terminal on the USB Serial/JTAG port. The message is lost if the terminal
    does not open the port in this time.
- esp-hal forces VBUSVALID, so the `ENABLED` bit of `/devices/usb/usb0`
  (feature `usb-device-status`) is always set while the firmware runs. A removed cable shows as `SUSPENDED`.

Limits of the human interface emulation:

- The HID descriptor does not declare the boot protocol, so the keyboard does
  not work in a BIOS, UEFI or a bootloader, only in a running operating system.
- Remote wake-up is not supported: the device cannot wake a suspended computer.

Check the enumeration:

- Linux: `lsusb -d 1209:0001` lists the composite device, and
  `lsusb -d 1209:0001 -v` shows the CDC-ACM and HID interfaces. The console
  appears as `/dev/ttyACM0`. HID input events appear on an `event` node of
  `/dev/input/by-id/`: list them with `evtest`, then press a key of a shortcut
  to see the events. `ls /devices/human_interface` on the board lists
  `emulation`. ModemManager may probe the test identifier and claim the
  CDC-ACM port; stop it with a udev rule, for example
  `/etc/udev/rules.d/99-xila-test-usb.rules` containing
  `ATTRS{idVendor}=="1209", ATTRS{idProduct}=="0001", ENV{ID_MM_DEVICE_IGNORE}="1"`,
  then `udevadm control --reload-rules`.
- Windows: Device Manager shows a USB composite device with a USB serial
  device (COM port) and a HID keyboard, mouse and consumer control. The
  console opens on the COM port with any terminal program at 115200 baud.
- macOS: System Information, USB, shows the composite device. The console
  appears as `/dev/tty.usbmodem*`; open it with `screen /dev/tty.usbmodem* 115200`.

Drive the emulation from the board's shell by writing 8-byte messages to
`/devices/human_interface/emulation` (kind 1 keyboard, 2 consumer control,
3 mouse, 4 system control; see Core's `devices/src/human_interface.rs`). For
example, a consumer play/pause message is the 8 bytes `02 cd 00 00 00 00 00 00`,
followed by the release `02 00 00 00 00 00 00 00`. A keyboard message holds the
full pressed state, so send the release `01 00 00 00 00 00 00 00` after a key
press; for example left shift + A is `01 02 00 04 00 00 00 00` and its release
is the all-zero keyboard message. The `GET_STATUS` control command of kind
`b'h'` returns whether a computer is connected and the keyboard LED state. On
the computer, the keyboard LED state (num lock, caps lock, scroll lock) comes
back through `indicators()`.

Hardware validation of the HID reports is open: write 8-byte messages to
`/devices/human_interface/emulation` from the shell and check the key presses,
media keys and mouse moves on the computer with `evtest` on Linux.

## Station profile

A successful connection requested by Settings or another client saves
`/configuration/system/wifi.json` in LittleFS as root (user ID 0) with mode
`0600`. An unsuccessful attempt leaves the previous profile in place. The
firmware uses the saved profile at the next boot. With no profile, the radio
starts idle and can scan. An explicit disconnect stops retries for the current
radio session. A failed attempt or lost link retries after 2, 4, 8, 16 and
32 seconds, then at intervals of up to 60 seconds. Turning the radio off ends
association, retries and scanning after the current operation completes.

For a manual profile, write this document. The file is at most 512 bytes.
Keep credentials in a private file outside the checkout and out of shell
commands and console transcripts.

```json
{"version":1,"ssid":"my network","authentication":"wpa2_personal","credential":"my passphrase"}
```

- `ssid`: the network name, 1 to 32 bytes of UTF-8, without carriage returns,
  line feeds or NULs.
- `authentication`: `open` or `wpa2_personal`.
- `credential`: for `wpa2_personal`, a passphrase of 8 to 63 printable ASCII
  bytes or a 64-digit hexadecimal key. For `open`, an empty text.

The profile holds no address. The station uses DHCP. The firmware restarts DHCP
when the lease can be wrong: the station joins another network name, it joins
another access point of the same network, or the radio was off. The restart
clears the previous address, route and DNS server before the new link is
reported up. A reconnection to the same access point keeps the lease. Roaming
between access points of one network also restarts DHCP. An open connection can
continue only when the server gives the same address again.

A static address needs the `static-address` feature of Settings and the
`network_persistent_configuration` feature of Xila. This board enables neither
([decision 0106](../../../documentation/decisions/0106-wifi-profile-without-address.md)).

## Verified HTTPS

The board enables Wi-Fi and the `transport_layer_security` feature by
default. The firmware contains the HTTPS client only when
`XILA_TLS_ANCHOR_PUBLIC_KEY` is set at build time
([decision 0079](../../../documentation/decisions/0079-wt32-sc01-plus-verified-https.md)).
Set it to the trust store publisher's 64-digit hexadecimal Ed25519 public
key, then run the board build task, for example
`mise run build:wt32-sc01-plus-application`. The firmware mounts the client
at `/devices/network/https_client`. The client fits the 5.5 MiB firmware
slots of layout revision 3
([decision 0117](../../../documentation/decisions/0117-code-store-partition-on-the-wt32-sc01-plus.md)).

- Without the variable, the build prints a warning that verified HTTPS is
  not built. The image has no TLS code. Its size differs from the image
  without the feature by a few KiB in either direction, because link-time
  optimization inlines differently. The Core feature still costs 312 bytes
  of heap in the network manager and 8 bytes for each TCP socket
  ([core#1320](https://github.com/xila-project/core/issues/1320)). The
  release workflow and continuous integration do not set the variable, so
  their images have no HTTPS client until
  [platforms#186](https://github.com/xila-project/platforms/issues/186)
  chooses the official publisher key.
- The development release (`.github/workflows/development-release.yml`)
  builds this board with the interim publisher key of
  `trust/anchor-publisher.public` and seeds the signed anchors of
  `trust/anchors`
  ([decision 0081](../../../documentation/decisions/0081-verified-https-in-wt32-sc01-plus-development-releases.md)).
  Its images install packages from the official registry over verified
  HTTPS. [`trust/README.md`](../../../trust/README.md) lists the hosts and
  the roots.
- A value that is not 64 hexadecimal digits stops the build. The registry
  root key cannot replace the publisher key: it verifies registry metadata,
  not HTTPS servers.
- With the key, the image needs 899,952 bytes more flash, 2,176 bytes more
  static RAM and 3,824 bytes more code in internal RAM (`.rwtext`), measured
  on 2026-12-20. The main stack of the default variant goes from 51,920 to
  45,928 bytes. The USB human interface variant reserves 4 KiB less internal
  heap, so that the main stack keeps 40 KiB.

Espressif Rust 1.100.0.0 generates incorrect loads in the TLS handshake
parser of Rustls
([platforms#432](https://github.com/xila-project/platforms/issues/432)). With
the key, the board build tasks pass `-C llvm-args=-combiner-disabled` to the
final binary and set `XILA_XTENSA_COMBINER_DISABLED=1`. The build script of
`xila-firmware-espressif` stops an Xtensa build with the key that does not
set this variable. `cargo check` and Clippy generate no machine code: with the
key, set the variable for that one command, for example
`XILA_XTENSA_COMBINER_DISABLED=1 cargo clippy ...`. Do not export it in your
shell, because it would also hide a later build without the option. `mise run check:wt32-sc01-plus-literal-loads`
builds the client with a check public key and checks the machine code. It
writes `target/espressif-emulator/wt32-sc01-plus-literal-loads.elf`. Do not
install that file on a board.

A build with the key is not ready for a release:

- The anchor file format has no algorithm identifier and no rollback
  protection ([core#1322](https://github.com/xila-project/core/issues/1322)).
- Network time is not authenticated
  ([core#1008](https://github.com/xila-project/core/issues/1008)). An
  attacker on the network path can move the validation time into the
  validity period of a certificate.
- The build uses WebPKI `0.104.0-alpha.9`. A release needs a stable WebPKI
  with both Key Usage checks
  ([core#1011](https://github.com/xila-project/core/issues/1011)).

Set `XILA_TRUST_ANCHORS_DIRECTORY` to the directory of signed anchor files
when you build the seed image. To update an existing device, install new
signed files in `/system/trust/anchors` as root. The browser example uses
its browser's trust store. See the
[Core trust store format](https://github.com/xila-project/core/tree/main/subsystems/network#trust-store)
for the file layout and permissions.

The board allows two concurrent TLS connections. A missing or invalid
anchor prevents the connection. HTTPS requires a successful network time
synchronization. The client rejects UTC before the firmware build date or
before the latest time already observed by TLS.

To leave the feature out, use `--no-default-features` and name the other
board features. `mise run check:wt32-sc01-plus-release-literal-loads` checks
the features and the key of the configuration that continuous integration
and the releases build: the default features and `console_management`,
without a key. It builds without debug information to stay inside the time
limit of continuous integration, and debug information changes the generated
code: on 2026-12-20 its `.text` was 15,242 bytes smaller than in the released
build. A check of the released build itself, with debug information, passed
on the same day (decision 0079).

## Packaged services

The optional `services` feature starts [packaged services](../../../firmware/espressif/README.md#packaged-services)
before login, each package with its own user. It is off by default. For a service that reads
Modbus TCP and publishes over MQTT, pass
`--features services,tcp_client_device,mqtt`. Install the program and its
service file and configure Wi-Fi before unattended use.

## TCP client

Pass `--features tcp_client_device` to mount `/devices/network/tcp_client`
for protocols such as Modbus TCP. The device is off by default. It permits
root and the group `network.clients` to open plain TCP connections to any host
and port. The services of a package are in this group if one of their service
files has the network right `connect`.

## MQTT client

The MQTT client is off by default. To include it, pass `--features mqtt`. The
firmware then mounts `/devices/network/mqtt_client`. Every account can read and
write this node, as for the HTTP client. A packaged service needs the network
right `connect`. The network rights of other programs do not apply to device
nodes. Connections over TLS need the `transport_layer_security` feature
and `XILA_TLS_ANCHOR_PUBLIC_KEY` at build time. An idle session holds about
7.2 KiB of heap. A TLS session also holds one of the two TLS slots, which the
HTTPS client shares. See the [firmware feature
list](../../../firmware/espressif/README.md#other-features).

## Time synchronization

When Wi-Fi is enabled, the firmware sets the UTC clock from the network with
SNTP (UDP port 123) once an interface has an address, then resynchronizes
every hour. Until the first success, the clock starts from the build date, and
answers before the build date are rejected. The native example takes its
initial time from the host and synchronizes over the network when HTTPS and
networking are configured. The browser uses host time.

The servers come from `/configuration/system/sntp.json`, a JSON object written
by root only (root ownership, and neither the group nor others may write it),
for example:

```json
{
  "servers": ["time.example.com", "192.0.2.1"],
  "resync_interval_seconds": 3600
}
```

`servers` is a list of at most 3 host names or addresses, each at most 253
bytes. `resync_interval_seconds` is clamped to 60 s up to 7 days. Without the
file, the firmware queries `pool.ntp.org` every hour: that name is a
placeholder only, because the NTP Pool asks vendors not to ship the standard
`pool.ntp.org` names as a default configuration; a vendor zone such as
`xila.pool.ntp.org` must be requested from the NTP Pool before release. An
absent or invalid file falls back to the defaults with one warning in the log.

## Light sleep

The default firmware includes the `power-management` feature. The policy
starts disabled. To enable light sleep at boot, put this JSON object in
`/configuration/system/power.json` and restart the board.

```json
{"policy":1}
```

Set `policy` to `0` to keep the policy disabled. The file must belong to root
and contain at most 128 bytes. Write permission for its group is allowed only
when the file belongs to the root group. Others must have no write permission.
A missing or invalid file leaves the policy disabled and logs a warning.

With the light sleep policy and no saved Wi-Fi profile, Wi-Fi starts off.
With a saved profile, Wi-Fi starts and joins the saved network.

Light sleep requires the screen to be off, the Wi-Fi radio to have stayed
off since boot, no active USB host or audio stream, and at least 20 ms until
the next timer. The timer wakes the board. See
[the board measurement plan](https://github.com/xila-project/platforms/issues/347)
for the current, wake and clock checks.

Use `GET_SLEEP_POLICY`, `SET_SLEEP_POLICY` and `GET_STATISTICS` on
`/devices/power` to read the policy, change it and read the sleep statistics
at run time. `SET_SLEEP_POLICY` requires write access and changes the policy
until the next restart. `GET_WAKE` and `SET_WAKE` return `Unsupported`
because the board has no configurable wake sources.

With `usb-serial`, the USB device holds a sleep lock from a bus reset, a
configuration or a resume until a suspend or a power removal. A removed cable
shows as a suspend. The timer is the only wake source. A cable that you plug in
during light sleep can thus fail to enumerate, and a resume of the host can be
missed ([platforms#565](https://github.com/xila-project/platforms/issues/565)).
No test on a board shows this behaviour yet.

Light sleep does not occur after the first Wi-Fi start, also when the radio is
off again. The scheduler deadlines are not yet preserved across light sleep
after Wi-Fi stops
([platforms#564](https://github.com/xila-project/platforms/issues/564)).

## Hardware smoke test

1. Boot without a profile. Check for `Wi-Fi: wlan0 registered`,
   `Wi-Fi: radio on; internal heap free before startup …, after startup … bytes`
   and the login prompt. Check that `ip address` shows `wlan0`, link down,
   with the station MAC from the board's eFuse.
2. On a graphical image with Settings, open Network → Wi-Fi, scan, select a
   2.4 GHz test network and connect. Verify the connection state, channel and
   signal strength. Reboot to check that the system remembered the network.
   For a console-only image, provision the root-owned profile privately in
   LittleFS and reboot. A valid profile logs `Wi-Fi: station profile loaded`.
3. For end-to-end traffic, use either a DHCP profile or the five-line static
   profile. Check that `ip address` shows `Enabled, Up` and the leased or
   selected IPv4 address. Check the gateway with `ip route`. Run `ping -c 4 <gateway>`, ping the board from a peer and run
   `dns_resolve <known hostname>`.
4. Power off the test access point and watch for `Wi-Fi: link lost (…)`.
   Bring it back and verify that the board reconnects without a reboot. Use
   Settings to disconnect and verify link down. Toggle the radio off and on,
   then scan again. With a wrong passphrase, check for
   `Wi-Fi: connection failed (authentication); retry scheduled` or the timeout
   or access-point error reported by the radio. Check shared captures for
   credential leakage.

The firmware records the startup in `/data/system/wifi_start` before
initializing the physical radio ([decision 0122](../../../documentation/decisions/0122-keep-the-radio-start-record-in-one-file.md)).
A timer-group watchdog covers initialization and the first saved-profile
association, including a vendor stall. A power cut also interrupts startup.
Thus the next boot tries one more time and logs
`Wi-Fi: previous startup was interrupted; trying once more`. If that startup is
also interrupted, the next boot leaves the radio off and logs
`Wi-Fi: previous startup was interrupted; radio stays off`. The boot after that
one tries again. An explicit radio enable in Settings retries startup at once.
A successful startup gives the automatic retry back ([decision 0101](../../../documentation/decisions/0101-retry-an-interrupted-wifi-startup-one-time.md)).
ESP32-S3 QEMU has no emulated radio. Its
Wi-Fi-enabled CI build reads a valid profile, reports radio unavailability
and reaches login.

## Internal SRAM

The firmware uses esp-hal 1.3.0, esp-radio 1.0.0-rc.0 and esp-rtos 0.5.0. The
scheduler uses TIMG0 timer 0. The Xila executor remains on the first core and
keeps SYSTIMER alarm 0. The radio's C hooks and scheduler task stacks
require cache-accessible internal SRAM. Rust allocations made by radio
threads, interrupts and calls into the radio library also use internal SRAM.
Normal Xila thread allocations prefer the 2 MiB PSRAM when it is available.

The linker enforces a 40 KiB minimum main stack. The Wi-Fi firmware reserves
212 KiB (217,088 bytes) for the internal heap. When `usb-human-interface` and
`transport_layer_security` are both enabled, and the build has a publisher key
(`XILA_TLS_ANCHOR_PUBLIC_KEY`), the firmware reserves 208 KiB
(212,992 bytes) for the internal heap to leave room for the stack. With the
`speaker` feature, the speaker DMA buffer and its descriptors (8,288 bytes)
come out of each of these heap reservations. The performance code of Wi-Fi runs
from the flash to make room for this heap ([decision 0123](../../../documentation/decisions/0123-run-the-wifi-performance-code-from-the-flash.md)).
LittleFS copies flash transfers
through an internal SRAM buffer so the ROM can access them with caches
suspended.
The radio caps frame buffers at six static receive, twelve dynamic receive
and eight dynamic transmit. At about 1.6 KB per frame they can account for
roughly 42 KB, plus scheduler stacks, management frames and WPA state.
Startup checks for 96 KiB of free internal heap. Record the startup heap
counters and the memory report at login, then measure under traffic.

Core's synchronous smoltcp device API offers no receive wake callback. The
Core runner polls at least every 20 ms while idle, and the driver raises the
radio receive queue from five to twelve frames to absorb bursts. An
interrupt-driven receive path needs a wake interface from Core.

## microSD card

The slot takes a microSD card. The firmware reads the card in native SD mode,
through the SDHOST controller, with a 1-bit bus at 20 MHz. The card holds a
LittleFS file system with 4096-byte blocks (eight sectors of 512 bytes). The
firmware supports no other file system on the card.

Format the card from Xila before first use. Formatting erases the card.

| Signal | GPIO |
|---|---|
| Clock | 39 |
| Command | 40 |
| Data 0 | 38 |
| Data 3 (chip select), held high | 41 |

Data 1 and data 2 are not connected, so the bus cannot be wider than 1 bit.
The firmware holds data 3 high from before the first command: a card that
sees it low at the first command selects SPI mode, which the controller does
not support.

### GPIO 38 and RS-485

The board's datasheet maps the RS-485-B connector to the same signal as data 0
of the card, GPIO 38. This firmware gives GPIO 38 to the card and does not use
the RS-485 connector. Do not connect an RS-485 device to that connector while
a card is in the slot. A future RS-485 driver must not start on a board that
has a card in the slot. The wiring comes from the datasheet and is not
measured.

### Boot and mount

- The firmware looks for a card once, at boot. The slot has no card-detect
  line, so a card inserted or removed later is not noticed before the next
  boot. Removing a card while it is in use can damage its file system.
- With no card, the boot log has one line: `Xila: SD card: none (…)`, and the
  boot continues.
- With a card, the boot log shows its type, product, capacity, bus mode and
  clock: `Xila: SD card: SDHC "…", … GiB (… sectors of 512 bytes), native SD
  mode, 1-bit bus, … kHz`.
- The card is the block device `/devices/storage/sd_card`. Only its owner
  (root) can read and write it. Do not write it while LittleFS is mounted.
- A card that holds LittleFS is mounted at `/media/sd_card`.
- The root of a new card is a shared directory, as `/data/shared`: every
  user can create files and directories in it, and only the owner of an
  entry can remove or rename it. LittleFS creates the root without
  permissions, so the firmware sets them at the first mount. It does not
  change them after that, unless the root user removes all permissions from
  the root directory: the next boot shares it again.
- A card that does not hold LittleFS is not mounted and not changed. The boot
  log says so.

### Format

The default `storage-format` feature installs the native `format` command.
To erase a card and mount a new LittleFS file system, run this command as
root.

```text
format /devices/storage/sd_card
```

Type `/devices/storage/sd_card` again at the prompt. The command erases the
card and mounts it at `/media/sd_card` without a reboot. If the command
reports that the resource is busy, close files, directory handles, and raw
device handles for the card before you retry. The new file system is a shared
directory.

Use `format --yes /devices/storage/sd_card` only when the calling script has
already confirmed that the card can be erased. The firmware mounts existing
LittleFS cards at boot. It formats a card only through the command.

### Test

To write a 256 KiB file to the mounted card, read it back and compare it, type
these commands:

```
sudo command_line_shell
echo test > /configuration/system/test_sd_card
reboot
```

The boot log shows `Xila: SD card test: passed; wrote 256 KiB in … ms, read it
back in … ms`, or the reason for the failure. The firmware removes the file
`/media/sd_card/xila_test.bin` afterwards.

### Limits

- The firmware transfers one 512-byte sector at a time, and the processor
  waits for each transfer. A write can take tens of milliseconds when the card
  does internal work.
- The firmware does not send erase commands to the card. The card erases
  internally. An `ERASE` request on the block device succeeds and changes
  nothing.
- Single-sector transfers limit the speed to a fraction of the bus speed
  (2.5 MB/s for a 1-bit bus at 20 MHz). platforms#220 tracks multi-sector
  transfers.

### Tested cards

| Card | Date | Result |
|---|---|---|
| SanDisk SDXC "SN64G", 59.47 GiB (manufacturer `0x03`, revision 128, 2019-10) | 2026-11-24 | Detection, format, mount and persistence pass. Test file with 512-byte LittleFS blocks (before the change to 4096-byte blocks): 256 KiB written in 1129 ms (227 KiB/s), read in 1458 ms (176 KiB/s). With 4096-byte blocks: written in 1022 ms (250 KiB/s), read in 378 ms (677 KiB/s). The `administrator` user can list, write and read files on the card. |

## GPIO

The firmware mounts devices on the pins of the Extended IO connector (J5).
For GPIO devices, `/devices/gpio/pin<number>` uses the GPIO number of the
ESP32-S3. The pin table is `src/hardware/gpio.rs`. The tracking issue is
[platforms#221](https://github.com/xila-project/platforms/issues/221), and the
control commands are in Core's `devices/src/gpio.rs`
([core#384](https://github.com/xila-project/core/issues/384)).

Source: Wireless-Tag WT32-SC01 Plus datasheet V1.3, table 2 "Extended IO
Interface", and the schematic of the same document.

| Connector pin | Signal | GPIO | Device |
|---|---|---|---|
| 3 | EXT_IO1 | 10 | `/devices/gpio/pin10` |
| 4 | EXT_IO2 | 11 | `/devices/pwm/main` |
| 5 | EXT_IO3 | 12 | `/devices/gpio/pin12` |
| 6 | EXT_IO4 | 13 | `/devices/gpio/pin13` |
| 7 | EXT_IO5 | 14 | `/devices/gpio/pin14` |
| 8 | EXT_IO6 | 21 | `/devices/gpio/pin21` |

Pins 1 and 2 of the connector are +5 V and GND. The pins are 3.3 V logic.

### Withheld pins

The firmware creates a device for no other pin. The `CONFIGURE` command of a
device reconfigures its pin, so the firmware withholds every pin that the board uses. No device
can then change the display, the touch panel, the console, the flash, the PSRAM,
the microSD slot or the RS-485 transceiver. The datasheet names these pins:

| Function | GPIO | Table |
|---|---|---|
| LCD data, write clock, command or data, reset, backlight, frame sync | 0, 3, 4, 8, 9, 15, 16, 17, 18, 45, 46, 47, 48 | 5 |
| Touch panel: interrupt, I2C data, I2C clock | 7, 6, 5 | 5 |
| microSD slot: CS (data 3), MOSI (command), CLK, MISO (data 0) | 41, 40, 39, 38 | 4 |
| RS-485 transceiver: RXD, RTS, TXD | 1, 2, 42 | 8 |
| Audio amplifier: LRCK, BCLK, DOUT | 35, 36, 37 | 7 |
| Debug connector UART0: TXD0, RXD0 | 43, 44 | 1 |
| USB: D-, D+ (the console) | 19, 20 | |
| Flash and PSRAM of the module | 26 to 32 | |

The other connectors carry no free GPIO signal:

- The RS-485 connector (J7) carries the differential lines A and B, the ground
  and +5 V. The transceiver uses GPIO 1, 2 and 42. The datasheet remark of
  RS485-B (table 6) is "SD card data input": GPIO 38 and the RS-485 B line may
  share a pin. See "GPIO 38 and RS-485" in the microSD section: keep the RS-485
  connector unused while a microSD card is in use.
- The debug connector (J3) carries UART0 and BOOT (GPIO 0). Table 1 gives
  "GPIO 14" as module pin of the GND row. The schematic shows GND there, and
  the datasheet gives GPIO 14 as EXT_IO5, so this README treats the entry as a
  datasheet error.
- The speaker connector (J4) carries the amplifier outputs.

### Use

The command-line shell has no command that sends GPIO control commands. Check
the devices with:

```
ls /devices/gpio
```

The output lists the GPIO devices for the current firmware features.
Applications use the `CONFIGURE`, `RELEASE` and `GET_CAPABILITIES` control
commands of kind `b'g'` on `/devices/gpio/pin<number>`, and then read or write
one byte (`0` or `1`). A read or write fails with `DeviceUnavailable` until
`CONFIGURE` configures the line. `RELEASE` returns the pin to high impedance.
Closing the device does not release the pin: the pin keeps its configuration,
and an output keeps its level, until an application sends `RELEASE` or
`CONFIGURE` again. Release on close is tracked in
[core#384](https://github.com/xila-project/core/issues/384).

Hardware validation is open: see the status in platforms#221.

## Design decisions

- [0036.  Board crates declare the exposed and withheld GPIO pins](../../../documentation/decisions/0036-board-gpio-exposed-and-withheld-pins.md)
Design decisions that concern this crate:

- [0005.  Board portfolio: a small, deeply qualified reference set](../../../documentation/decisions/0005-board-portfolio.md)
- [0006.  Repository layout: one driver crate per backend family](../../../documentation/decisions/0006-repository-layout.md)
- [0010.  CI installs native packages through mise; host tests use nextest](../../../documentation/decisions/0010-ci-packages-and-nextest.md)
- [0013.  CI and releases run only locked or tagged revisions](../../../documentation/decisions/0013-locked-revisions-in-ci.md)
- [0023.  One shared Espressif firmware crate and one crate per board](../../../documentation/decisions/0023-espressif-board-layout.md)
- [0027.  The WT32-SC01 Plus mounts the WebAssembly runner](../../../documentation/decisions/0027-wasm-runner-espressif-boards.md)
- [0028.  WT32-SC01 Plus clocks: 240 MHz CPU and 80 MHz memories](../../../documentation/decisions/0028-wt32-sc01-plus-clocks.md)
- [0031.  microSD card support on the WT32-SC01 Plus](../../../documentation/decisions/0031-microsd-wt32-sc01-plus.md)
- 0034. Wasm memory growth allowance is set per board (superseded by 0043; see the index)
- [0035.  mold linker for host Linux builds](../../../documentation/decisions/0035-mold-linker.md)
- [0048. Use compact software SHA-2 on Espressif targets](../../../documentation/decisions/0048-compact-sha2-on-espressif.md)
- [0050.  Remap source paths with stable compiler flags](../../../documentation/decisions/0050-stable-source-path-remapping.md)
- [0073. Two 6 MiB firmware slots and an ESP-IDF rollback bootloader on the WT32-SC01 Plus](../../../documentation/decisions/0073-wt32-sc01-plus-two-firmware-slots.md)
- [0117. A code store partition on the WT32-SC01 Plus](../../../documentation/decisions/0117-code-store-partition-on-the-wt32-sc01-plus.md)
- [0079. Build verified HTTPS on the WT32-SC01 Plus when a publisher key is set](../../../documentation/decisions/0079-wt32-sc01-plus-verified-https.md)
- [0081. Build verified HTTPS into the WT32-SC01 Plus development releases](../../../documentation/decisions/0081-verified-https-in-wt32-sc01-plus-development-releases.md)
- [0127. Start a product from its declaration](../../../documentation/decisions/0127-start-a-product-from-its-declaration.md)

## Flashing with nanoflash

The board layout and manifest are in this directory. Build the firmware, set `FLASH_PORT`, then run `mise run flash:wt32-sc01-plus`. The default task writes the bootloader, partition table and firmware into `firmware-a` and erases `update-state`. It does not write the storage: a board with the earlier storage needs a new storage image ([storage format 2](../README.md#storage-at-boot)). It first reads the partition table on the board and stops if the entry of the storage partition is not the same as in the layout: its type, offset, size, label and flags. The files can be lost if the task continues. See the migrations from layout revisions 1 and 2 in [the board guide](../README.md). To delete all stored files, build the storage image and run `mise run flash:wt32-sc01-plus-erase-storage`.

The layout is revision 3 (decisions 0073 and 0117): two firmware slots of 5.5 MiB for over-the-air updates, the boot state (`update-state`) and the update floors (`update-floors`, 8 KiB at `0x13000`) of the over-the-air update, 1 MiB at `0xB20000` for native programs that run from the flash (`code-store`, no firmware uses it yet), and 4,063,232 bytes of storage at `0xC20000`. The bootloader in `bootloader.bin` is built from ESP-IDF v6.1.1 with the configuration in `bootloader/sdkconfig.defaults`. It has the trial boot and the rollback of the ESP-IDF bootloader. To build it again and compare it with the committed file, run `mise run check:espressif-bootloaders wt32-sc01-plus`. The task downloads ESP-IDF, its Xtensa GCC and its Python packages into `target/espressif-bootloader`.
