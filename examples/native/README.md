# Native example

Prepare an independent reference disk, then run the example:

```sh
mise run image:native
cargo run -p xila-native-example --bin native_example -- --terminal --no-network \
  --seed-image target/seed/native/seed.img
```

Use `--gui` for the graphical interface. The default live disk is `./drive.img`;
select another with `--disk-path PATH`. The default seed path is `./seed.img`.
When packaging the executable, distribute a matching seed alongside it, or pass
its explicit path. The default disk size is 16 MiB; custom seeds and
`--disk-size BYTES` must agree.

Host audio is enabled by default (the `audio` feature), so audio applications
such as Synth can play through the default host output. Linux builds require
ALSA development files (`libasound2-dev` and `pkg-config` on Debian/Ubuntu,
installed by `mise bootstrap packages apply --manager apt`). Build with
`--no-default-features` for a silent runtime without ALSA, as the container
image does.

Only an absent live disk is imported. Import validates a temporary copy before
publishing it without replacement. Existing disks do not require a seed and are
never resized or automatically reformatted, including empty or corrupt files.
If a disk does not mount, the program names it, does not change it and stops.
The disk can be damaged, or a different version of Xila wrote it. No tool
converts it. To start another installation, choose a different disk path. Do
not delete a disk that contains data you want to keep.

A new installation has no account. The first login asks for a user name, a
password and its confirmation, then creates that account and starts its
session. The account's primary group is its own private group, and it also
gets membership in the `sudo` group.

Ctrl+C cancels a password prompt. On Linux and macOS, Ctrl+D on an empty line
does the same. At the login prompt, this stops Xila.

Existing accounts and passwords load on subsequent starts, except on disks made
before Core derived passwords with PBKDF2
([core#1166](https://github.com/xila-project/core/pull/1166)). Accounts on such a
disk keep SHA-512 credentials and cannot log in. Choose a new disk path, or move
the old disk away, to start again from the seed image. Explicit pending installation
state permits completion after interruption without resetting saved credentials.
Applications and shortcuts are already in the image; startup performs no guest
compilation or bundled application installation. The native bundle includes
Calculator, Clock, Digits, Hardware Lab, Pixel Painter, Serpent, Story Writer, Synth,
Text Editor, Tile Merge and Weather. Updating the reference image does
not replace applications on existing disks.

See the [profiling guide](../../tools/profiling/README.md) to prepare and select
a seed image before measurement.

With the `audio` feature enabled, the example mounts `/devices/audio/playback`
using the default host audio output, and logs `Native audio ready`. Audio
initialization failures are logged and leave the rest of the OS usable. To
check output without speakers, route the runtime to a PipeWire null sink and
record its monitor:

```sh
pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=xila-test media.class=Audio/Sink object.linger=true audio.position=[FL FR] }'
pw-record --target xila-test -P '{ stream.capture.sink=true }' capture.wav &
PIPEWIRE_NODE=xila-test cargo run -p xila-native-example --bin native_example -- --display-driver headless
```
See [Synth](https://github.com/xila-project/applications/blob/main/executables/synth/README.md) for controls, silent mode and checks.

## Windows and macOS

The example also runs on Windows (x86-64) and macOS (Apple processors). The
workflow [`desktop.yml`](../../.github/workflows/desktop.yml) builds it, runs its
tests, uses it with the mouse and the keyboard, and keeps an archive for each
system as a workflow artifact. The archive holds the program, `seed.img`, the
license texts and `README.txt`, which tells how to start Xila.

| Function | Linux | Windows and macOS |
|---|---|---|
| Window, mouse, wheel, keyboard, clipboard, audio | yes | yes |
| WebAssembly applications, storage, `--terminal` | yes | yes |
| Debug application and `xila-debug` | yes | yes |
| Network | yes | no: Xila logs one message and starts |
| Native programs of packages, `c_demo` | yes | no |
| Serial ports of the computer (`--uart`) | yes | no: the option does not exist, and Xila does not start with it |
| Human interface emulation | yes | no: the device does not exist |

On a dense display, each Xila pixel uses a whole number of display pixels: 2 on
a display with a scale of 200%, if the window then fits the display. The text
stays sharp, and `--resolution` gives the size of the screen that Xila sees.

To close Xila, close its window: Alt+F4 on Windows, Command+Q on macOS. If the
shutdown fails, close the window again to force the exit. Xila then loses the
data that it did not commit.

Close Xila before you end the session or stop the computer, and do not use "Quit"
in the Dock of macOS. These stop Xila without the storage commit, and data of open
files can be lost ([issue 804](https://github.com/xila-project/platforms/issues/804)).

The socket of the Debug application is in `%LOCALAPPDATA%\xila-debug` on Windows.
Only the default Cargo features of the example are supported on Windows and macOS.

### Build on Windows

Install the Microsoft C++ build tools, Clang and Git for Windows. The tasks of
mise are shell scripts. Run them in Git Bash with this setting:

```sh
export MISE_WINDOWS_DEFAULT_INLINE_SHELL_ARGS="bash -c"
```

The program has no signature. If Windows shows "Windows protected your PC",
select "More info", then "Run anyway". While the user moves or resizes the
window, Windows stops the event loop and the screen of Xila does not change.

### Build on macOS

Install the Command Line Tools with `xcode-select --install`. The program has no
signature. macOS blocks the files of an archive that a browser downloaded: before
the first start, run `xattr -dr com.apple.quarantine .` in the extracted
directory. `README.txt` of the archive gives the other method.

## Network

The network is available only on Linux. Without `--no-network`, the example connects through the TAP interface `xila0`
(`--interface-name` selects another one). Xila uses `192.168.69.1` and the host
uses `192.168.69.100`. Prepare the host once after each start of the computer:

```sh
mise run network:setup
```

The task runs these commands with `sudo`, and can run again without adding a
rule twice:

```sh
sudo ip tuntap add dev xila0 mode tap user "$USER"
sudo ip address replace 192.168.69.100/24 dev xila0
sudo ip address replace fe80::100/64 dev xila0
sudo ip address replace fdaa::100/64 dev xila0
sudo ip link set xila0 up
sudo sysctl -w net.ipv4.ip_forward=1
sudo iptables -t nat -A POSTROUTING -s 192.168.69.0/24 ! -o xila0 -j MASQUERADE
sudo iptables -I FORWARD -i xila0 -j ACCEPT
sudo iptables -I FORWARD -o xila0 -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT
```

The two `FORWARD` rules are necessary on a host with Docker, which sets the
policy of that chain to `DROP`. Without them, requests of Xila to the internet
fail. `mise run network:teardown` removes the rules and the interface. It leaves
IPv4 forwarding enabled.

When `xila0` does not exist, the example runs a similar setup itself with `sudo`.
When it exists, the example changes nothing on the host. It logs a warning if
the host address or IPv4 forwarding is missing. It cannot read the firewall
rules without root.

## Serial ports

On Linux, `--uart NAME=PATH` mounts a host serial port at `/devices/uart/<NAME>`
(repeat the option for up to 16 ports; no device path is built in):

```sh
cargo run -p xila-native-example --bin native_example -- --terminal --no-network \
  --seed-image target/seed/native/seed.img --uart rs485=/dev/ttyUSB0
```

Each port starts in raw mode at 115200 baud, 8 data bits, no parity, 1 stop bit
and no flow control. Applications change the settings with `SET_CONFIG`; the
driver reads the settings back and rejects a speed that differs by more than
2 percent.

The user running the example needs read and write permission on the device node
(for example membership in the `dialout` group on Debian and Ubuntu). The driver
sets `TIOCEXCL` for exclusive access; processes with `CAP_SYS_ADMIN` are not
blocked.

Known limits:

- `poll_drain` and `configure` check `TIOCOUTQ`, then `TIOCSERGETLSR`
  (`TIOCSER_TEMT`). Drivers that return `ENOTTY` or `EINVAL` for `TIOCSERGETLSR`
  fall back to `TIOCOUTQ`, which does not count bytes still in a hardware FIFO
  or shift register.
- After an unplug or hangup, reads return an I/O error and the node stays
  unusable until the example restarts (platforms#808).
- The example does not drop virtual file system nodes at exit (including
  `power_off`, signals and panics), so it does not restore the port's original
  `termios` settings. The kernel clears `TIOCEXCL` when the process exits.

## Packaged services

The example mounts `/devices/network/mqtt_client` and
`/devices/network/tcp_client`, and starts the services of the installed packages
at each start. An administrator approves the services of a package:

```sh
sudo package install /temporary/example.xpk --public-key /temporary/package.pub --allow-services
```

The services start at the next start of the example. Their messages go to the log:
read them with the `log` command, as `root` or as a member of `sudo`. With
`--terminal`, a terminal shows only warnings and errors after the services start.
If the standard input is not a terminal, the standard output shows the messages
too. `xila-runtime` can also install such a package, but it starts no service and
has no network.

## Inspecting the graphical UI

The graphical interface uses the native window driver by default. Select the
output-only headless driver to run without an X11 or Wayland display server:

```sh
cargo run -p xila-native-example --bin native_example -- --display-driver headless --resolution 800x600
```

`--resolution` applies to either graphical driver. Headless resolutions are
limited to 2,073,600 pixels. Use `--display-driver native` to select the window
driver explicitly. The headless mode starts the Debug application automatically
in the background, so it does not cover the UI being inspected. The
display-driver option conflicts with `--terminal`.

In a second terminal, run the host client as the same OS user as the runtime:

```sh
cargo run -p xila-drivers-native --bin xila-debug -- diagnostics
cargo run -p xila-drivers-native --bin xila-debug -- resolution
cargo run -p xila-drivers-native --bin xila-debug -- screenshot /tmp/xila-ui.png
cargo run -p xila-drivers-native --bin xila-debug -- ui-tree
cargo run -p xila-drivers-native --bin xila-debug -- wait-for --text Settings --timeout-ms 3000
cargo run -p xila-drivers-native --bin xila-debug -- pointer move 120 80
cargo run -p xila-drivers-native --bin xila-debug -- pointer button press
cargo run -p xila-drivers-native --bin xila-debug -- key enter press
cargo run -p xila-drivers-native --bin xila-debug -- press-key enter
cargo run -p xila-drivers-native --bin xila-debug -- text 'hello xila'
```

The Debug application uses Xila graphics, task, and memory subsystem APIs for
screen capture, UI inspection, input injection, and diagnostics. The selected
driver only supplies display output and any physical inputs. The host client
receives a bounded raw RGBA screenshot and writes it as PNG to the requested
path. JSON headers are limited to 64 KiB and screenshot data to 8 MiB. The
transport is available on Linux, macOS and Windows. With the window driver, the
option `--debug-transport` starts the Debug application in the same way.

`wait-for --text TEXT` polls the UI tree for a case-sensitive substring of an
individual element's text. Its timeout defaults to 3000 ms and must be between
1 and 60000 ms; it covers connecting and receiving each response as well as
polling. It returns JSON and a nonzero status on timeout or transport failure.
A timeout with `error.truncated: true` means at least one snapshot omitted part
of the tree, so it cannot establish that the text was absent. Success means the
text was observed in a snapshot; it does not promise that the UI remains in
that state or that queued input has been consumed.

`key` and `press-key` accept the named keys `up`, `down`, `left`, `right`,
`escape`, `delete`, `backspace`, `enter`, `next`, `previous`, `home` and `end`,
case-insensitively (`Enter` is `enter`), plus the aliases `return`, `esc`,
`del`, `tab` (`next`), `prev`, `shift-tab` and `backtab` (`previous`), and
`arrowup`, `arrowdown`, `arrowleft` and `arrowright`. Any other single printable
ASCII character is a character key and keeps its case. `enter` confirms a text
field (the LVGL `READY` event).

`press-key` queues its press and release together. `text` accepts up to 4096
UTF-8 bytes, rejects control characters, and queues whole character pairs. The
client retries when the bounded input queue is full, for up to 30 seconds. Its
JSON response reports `status: "queued"`: applications may not have processed
the input yet. On an error, `confirmed_queued_bytes` is a UTF-8 byte offset for
the acknowledged prefix. `last_request_status: "unknown"` means the last
request may also have been queued; inspect the UI before retrying to avoid
duplicate input. Unicode is passed to LVGL text widgets; native Xila window key
events still expose only an 8-bit character and guest window events do not expose
key data. Applications that consume those events cannot reliably receive Unicode;
verify the destination widget before sending text.

### Verified HTTPS

The default `transport_layer_security` feature enables the native HTTPS
client. Set `XILA_TLS_ANCHOR_PUBLIC_KEY` to the trust store publisher's
64-digit hexadecimal Ed25519 public key before starting the example.
The example mounts `/devices/network/https_client` only when it has a valid
publisher key. When networking is enabled, the example starts the Simple
Network Time Protocol (SNTP) service. HTTPS requires the first successful
network time synchronization. Both HTTPS and SNTP reject time before the
build date. The build reads `SOURCE_DATE_EPOCH` in Unix seconds. Mise
defaults it to the commit time. Direct Cargo builds use the current time
when the variable is unset.

Set `XILA_TRUST_ANCHORS_DIRECTORY` to a directory of signed anchor files
before running `mise run image:native`. For an existing disk, install the
signed files in `/system/trust/anchors` as root. See the
[Core trust store format](https://github.com/xila-project/core/tree/main/subsystems/network#trust-store)
for the file layout and permissions.

When networking is enabled, the example also answers multicast DNS queries on
its TAP interface, so the host is reachable as `<host name>.local`
([platforms#382](https://github.com/xila-project/platforms/issues/382), Core
decision 0349). The host name comes from
`/configuration/system/multicast_dns.json`, written by root only; without the
file, the host answers as `xila-` followed by six hexadecimal digits of the
interface hardware address.

## Notifications

The default `notifications` feature mounts `/devices/notifications` in the
graphical mode. The graphical shell shows each message in a banner. Type this
command in Terminal:

```sh
echo "2Rain in one hour" > /devices/notifications
```

The [board guide](../boards/README.md#notifications) has the format and the
limits. With `--terminal`, the node does not exist, because the graphical shell
does not run.

## Selecting controls and waiting for state

Inspect `capabilities` first to discover the protocol version, operations and limits.
The tree covers the active screen and top/system layers after layout, including
shell chrome and popups. Screenshots composite those layers in display order.
Tree IDs are snapshot-local and must never be used as persistent selectors.

```sh
# Prefix these with cargo run -p xila-drivers-native --bin xila-debug --
capabilities
find --role textbox --name 'User name'
click --role textbox --name 'User name'
text administrator
wait-for --role textbox --name 'User name' --text administrator --timeout-ms 3000
click --role button --name Login
pointer click 120 80
wait-for --role buttonmatrix --button 7 --stable-ms 150 --timeout-ms 5000
click --role buttonmatrix --button 7
wait-for --role slider --name Volume --value 42 --enabled true
```

The example assumes an existing account named `administrator`, so it clicks the
`Login` button. On a
fresh image there is no account yet: the button is `Create account`, with
`New password` and `Confirm the new password` fields.

The login of an account in the `sudo` group opens the first boot assistant
until the user closes it once. Choose the button of each step, `Skip`, `Next` or
`Finish`, until the desktop shows.

`find` requires exactly one matching visible element and a complete tree.
`click` resolves a unique control under the graphics lock, hit-tests its current
clipped center, and atomically queues its pointer click. It rejects ambiguous,
obscured or truncated results. Click accepts exact `--role`, `--name`, `--text`
and `--button` predicates; `--button` selects a virtual matrix/keyboard button.
Roles accept LVGL class names or semantic roles. Other click predicates are
rejected rather than silently ignored. Coordinate clicks remain available.

`wait-for` accepts these predicates plus `--value`, `--checked`, `--focused`,
`--enabled` (boolean values are `true` or `false`) and `--layer screen|top|system`.
Its `--text` predicate is a substring; other string predicates are exact.
Hidden, fully clipped and transparent elements are excluded. A match describes
an observation, not general UI idle or input completion. Use widget-specific
state instead of a launcher label to establish app readiness. `--stable-ms`
requires a unique matching element's observed properties (excluding snapshot
indexes) to remain unchanged for that interval;
it does not freeze clocks, animations or other parts of the UI.

The tree includes geometry/clipping, raw LVGL state, scroll position, main-part
resolved colors, opacity, padding/gap, layout and font line height. Supported
range widgets include value/range; dropdowns/rollers include selection text;
matrices include up to 64 virtual buttons per widget and 128 across a tree.
Password widgets and their descendants redact text and content, while the
password textarea's public placeholder remains usable as a selector. Screenshot
content follows what LVGL visibly renders, including its normal password masking.

Tree responses keep a usable prefix within the 64 KiB header budget and mark
`truncated` when objects are omitted. Per-field truncation flags and
`buttons_truncated` expose content caps; UTF-8 is never split mid-character.
Visibility describes hidden state, geometry and opacity; it does not prove an
element is unoccluded. Click performs a separate hit-test. Per-app CPU/memory,
Wasm trap history, log streaming and global frame-idle guarantees are not
provided; `capabilities` reports unavailable instrumentation explicitly.

All ordinary requests, including the complete screenshot payload and text
queue retries, have a total deadline. The default is 30 seconds; put a
`--timeout-ms 1..60000` option before the command to change it:

```sh
cargo run -p xila-drivers-native --bin xila-debug -- --timeout-ms 500 screenshot /tmp/xila-ui.png
```

`wait-for` defaults to 3000 ms, honors a global `--timeout-ms` when supplied,
and lets a command-level `--timeout-ms` override that default. Duplicate flags
and unknown layer names are rejected.

## Wi-Fi control-plane demo

Run the deterministic mock alongside the headless UI, without TUN/TAP privileges:

```sh
cargo run -p xila-native-example --bin native_example -- --no-network --mock-wifi \
  --display-driver headless --resolution 800x600 \
  --disk-path /tmp/xila-wifi-demo.img --seed-image target/seed/native/seed.img
```

After login, open Settings → Network → wlan0. Its Wi-Fi panel controls the radio,
scans, connects, and disconnects through `/devices/network/wlan0`. The synthetic
`Xila demo` network uses WPA2 and the public test password `xila-demo`;
`Xila open` requires no password. Incorrect credentials exercise authentication
failure. The mock uses an explicit Xila task, 16 maximum scan results, and
configurable delays/outcomes. It does not control host Wi-Fi, persist profiles,
or provide Internet connectivity: its packet device is a smoltcp loopback.
A hardware or TAP packet device can use the same controller API independently.

Run the hardware-free VFS lifecycle regression with
`cargo test -p xila-drivers-native --test wifi`. Generic payload validation and command
identifier uniqueness are covered by `cargo test -p xila-network --test wifi_types`.

## Human interface emulation

On Linux, the example mounts `/devices/human_interface/emulation` through the Linux
`uinput` interface, so an application can make this computer receive keyboard, media
remote and mouse input from Xila (shortcuts, screenshots, play/pause, volume).

Applications write binary 8-byte messages to the node through the `File` API; see the
`device::human_interface` contract in Core for the message kinds. For example, the bytes
`01 00 04 00 00 00 00 00` are one keyboard message that presses A and
`01 00 00 00 00 00 00 00` releases all keys, and `02 CD 00 00 00 00 00 00` is one
consumer control message that presses play/pause. The Xila shell has no `printf` and
`/devices/...` is a Xila path, not a host path, so these messages cannot be sent from a
host shell. Watch the events on the host with `evtest` (select the
`Xila human interface emulation` device). The `GET_STATUS` control command reports
whether a computer is connected and the keyboard LED state.

Writing to the node needs write access to `/dev/uinput`. Grant it with the `input`
group:

```sh
sudo usermod -aG input "$USER"   # then log in again
```

or with a udev rule:

```sh
echo 'KERNEL=="uinput", MODE="0660", GROUP="input"' | sudo tee /etc/udev/rules.d/99-xila-uinput.rules
sudo udevadm control --reload-rules
```

If `/dev/uinput` cannot be opened, the runtime logs one warning with the actual error,
does not mount the device and still starts. When the error is "No such file or
directory", the `uinput` kernel module is not loaded: run `sudo modprobe uinput`.

### Hardware check with evtest

On a computer where `/dev/uinput` is writable, an ignored integration test drives the
real virtual device with harmless inputs (F24, Caps Lock, volume up and down, mouse
moves, horizontal pan). In one terminal, run the test:

```sh
cargo test -p xila-drivers-std --features human-interface -- --ignored --nocapture uinput_hardware
```

The test creates the `Xila human interface emulation` device, prints its
`/dev/input/event*` path (found under `/sys/devices/virtual/input`) and waits 10
seconds. During that time, open the printed path with `evtest` in another terminal,
for example:

```sh
sudo evtest /dev/input/event21
```

`evtest` only lists the devices that exist when it starts, so start it after the test
has created the device. The test then prints one line per step, 300 ms apart, reads and
prints the keyboard indicators after the Caps Lock step, and never sends anything that
types text, opens programs or changes the power state. Without write access to
`/dev/uinput` the test prints the error and returns without failing.

## Startup application

With the graphical interface, a disk holding `/configuration/system/startup.json`
boots into that one application instead of the graphical shell and its login,
as on the boards (see [the startup application](../../firmware/startup_application/README.md)).
For example, `{"shortcut": "settings", "user": "root"}` starts Settings full
screen. If the file is invalid or the application cannot start, the log says
why and the graphical shell starts. The terminal interface ignores the file.
`cargo test -p xila-native-example --test startup_application` checks it
headless through the Debug transport.

## System activity dashboard

The native System activity app reports uptime, registered tasks and allocator
usage with asynchronous refresh, explicit unavailable metrics, and a bounded
start/stop demo workload. See [its metric sources and smoke test](https://github.com/xila-project/applications/blob/main/executables/activity/README.md).
It is compiled into the native runtime; it has no guest Wasm binary.

## Digits demo

The `neural-network` default feature mounts a runtime CPU model loader at
`/devices/nn/cpu` (no model is embedded in the firmware);
`--no-default-features` omits it along with host audio. Applications write a
TFLite model to that node and send the `LOAD` control command; the Digits model
and guest belong to Applications, while this runtime selects the portable NN
backend.
Both reference image profiles include the signed `dev.xila.digits` release. Build
`mise run image:native` or `mise run image:browser`, then use a new disk to import
the updated seed and open **Digits** from the launcher. Existing disks keep their
installed applications.

For local development from the multi-repository workspace, create a Cargo patch
configuration:

```sh
python3 repositories/platforms/tools/dev/local_overrides.py \
  --core repositories/core --platforms repositories/platforms \
  --applications repositories/applications --output /tmp/xila-local.toml
cd repositories/applications
cargo build --config /tmp/xila-local.toml --target wasm32-wasip1 \
  --profile release-wasm -p xila-calculator -p xila-clock -p xila-weather \
  -p xila-pixel-painter -p xila-text-editor -p xila-synth -p xila-digits -p xila-hardware-lab \
  -p xila-tile-merge -p xila-serpent -p xila-story-writer -p xila-dashboard
cd ../platforms
tools/bundle_applications.sh ../applications \
  ../applications/target/wasm32-wasip1/release-wasm target/digits-bundles
cargo run --config /tmp/xila-local.toml -p xila-fs-image -- \
  target/digits-seed.img 16777216 --bundle native --bundles-dir target/digits-bundles
cargo run --config /tmp/xila-local.toml -p xila-native-example --bin native_example -- \
  --gui --no-network --disk-path target/digits-drive.img --seed-image target/digits-seed.img
```

The seed and bundle commands create new paths; choose another path on a second
run. Open **Digits** in the launcher, draw a digit, then release to recognize.
Use an absent demo disk path to import the new seed without changing an existing
installation. The same local bundles work with `--bundle wasm` for the browser
seed; copy that seed beside the browser runtime as described in its README.
Local patches rewrite Cargo.lock; do not commit those source substitutions.

## Install a package in the container image

The container image contains the `package` command. Use it to test a package
that you built and signed, without a board. Put the archive and its public key
in one directory, and mount this directory in the container:

```sh
docker volume create xila-state
xila() {
  docker run --rm --mount type=volume,src=xila-state,dst=/var/lib/xila \
    --mount "type=bind,src=$PWD/signed,dst=/mnt/xila/packages,readonly" \
    IMAGE run --mount host=/mnt/xila/packages,xila=/packages,ro -- "$@"
}
xila /applications/executables/package install /packages/example.xpk \
  --public-key /packages/package.pub
xila /applications/executables/wasm \
  /applications/bundles/PACKAGE/executables/EXECUTABLE.wasm
```

Replace `IMAGE`, `PACKAGE` and `EXECUTABLE`. The installed packages stay in the
`xila-state` volume. `xila-package key generate` writes the public key file.

- `run` starts the command as the Xila user `root`, so it needs no `sudo`.
- The image has no network. Without `--public-key`, the installation fails,
  because the command cannot read a repository.
- The image has no graphics. A graphical application installs, but it cannot
  start.

## Built-in native C sample

The host runtime links `xila-c-demo` from Applications and mounts
`/applications/executables/c_demo`. Log in to the terminal (on a fresh image,
create the first account at the login prompt: user name, new password and
confirmation), then run:

```text
/applications/executables/c_demo hello world
```

It prints its arguments, native ABI version and clocks, then writes and reads
`c-demo.txt` in the current user's home through the native C ABI. The Rust bridge
grants standard streams and the user's home; C borrows those startup objects.
This is compiled into the firmware and is not a dynamically loaded package.
The [Espressif boards](../boards/README.md#linked-c-programs) and
[Arduino Nano 33 BLE](../nano_33_ble/README.md#linked-c-programs)
also include this command when built with `native-linked`.

## Native programs of packages

On Linux on x86-64 or AArch64, the feature `native-executables` runs the native
programs of installed packages. It is off by default. Core refuses each other ELF
file
([Core decision 0409](https://github.com/xila-project/core/blob/main/documentation/decisions/0409-start-installed-native-programs.md)).
The feature `native-dev` also runs each ELF file that the user can execute. Use it
only for development. The programs have no sandbox.

## Shutdown

Leaving the shell (`exit`, end of input), the `poweroff` command and SIGINT or
SIGTERM all run Core's lifecycle pipeline and end this Xila process; the host
is never powered off or rebooted. `poweroff` and `reboot` call the lifecycle
API, which accepts a request only from users allowed to use the power device
`/devices/power` (root and the sudo group, mode 0660). Its native
implementation exits the process; `reboot` reports that restart is
unsupported.

The pipeline signals the shell and every application task it launched, waits up
to 5 seconds for them to finish, refuses to continue if files are still open
after that, freezes writes, unmounts LittleFS (syncing the disk image), then
powers off through `/devices/power` with the shell's status, 0 after
`poweroff`, or 128 + signal after SIGINT/SIGTERM. Signal handlers only update
atomics. If shutdown fails (an application ignores the stop request and keeps a
file open, or the disk cannot be synced), the process stays alive with every
resource retained and reports the error; another SIGINT/SIGTERM then forces the
exit, losing only data LittleFS had not committed. Runtime services (graphics,
network, Debug) are not joined and end with the process.

With `terminal-interrupt`, SIGQUIT (`Ctrl+\`) does what SIGTERM does. When
standard input is a terminal, Xila also ignores SIGINT, so a repeated Control+C
does not power it off. To stop Xila, use the `poweroff` command or SIGTERM. The
terminal sends SIGQUIT only while a command reads in canonical mode or does not
read. It does not send it at the shell prompt, which uses raw mode, or at a
password prompt: use `poweroff` or SIGTERM at the shell prompt, and SIGTERM at a
password prompt. When standard input is not a terminal, SIGINT still powers off.

## Console file transfer

The Cargo feature `console_management` adds the `transfer` executable. It is
off by default. Run `sudo transfer enable`, then `sudo transfer serve`, to
receive files over the console.

`mise run test:console-management` runs a session on a pseudo terminal. A
host logs in, sends a file, reads it back and runs `package list`.

## SSH server

The Cargo feature `secure-shell-server` adds the
[SSH server](https://github.com/xila-project/applications/blob/main/executables/secure_shell_server/README.md)
and its `secure_shell` command. It is off by default and needs the
[network](#network). Run `sudo secure_shell enable` in Xila, then
`ssh USER@192.168.69.1` on the host. The feature also enables
`terminal-interrupt`.

`mise run test:secure-shell-server` signs in with OpenSSH in private user and
network namespaces, without root. It needs `/dev/net/tun`, `unshare`, `ip`,
`ssh` and `ssh-keygen`.

## Crash reports

A panic saves a pending report beside the disk image. The default name is the
disk path followed by `.crash.pending`. Use `--crash-file PATH` to select
a different file. The next start imports the report after it mounts the disk
and loads the accounts. Use `crash list` or `crash show latest` in the shell.

Unix also records fatal signals. Linux captures the GNU build identifier
when present, the executable load offset, and a bounded stack window for
signals on registered executor threads.

## Design decisions

- [0037.  Share the startup steps of the two native binaries](../../documentation/decisions/0037-shared-native-startup-steps.md)
Design decisions that concern this crate:

- [0002.  Native networking: smoltcp over a TUN/TAP interface, opt-in](../../documentation/decisions/0002-native-tuntap-networking.md)
- [0071. Answer multicast DNS queries on the WT32-SC01 Plus, the classic WT32-SC01 Wi-Fi build and the native host](../../documentation/decisions/0071-answer-multicast-dns-on-network-boards.md)
- [0004.  Profiling is opt-in tooling; ordinary builds carry no instrumentation](../../documentation/decisions/0004-profiling-opt-in.md)
- [0005.  Board portfolio: a small, deeply qualified reference set](../../documentation/decisions/0005-board-portfolio.md)
- [0006.  Repository layout: one driver crate per backend family](../../documentation/decisions/0006-repository-layout.md)
- [0009.  Docker runtime image: separate builder, non-root user](../../documentation/decisions/0009-docker-runtime-image.md)
- [0010.  CI installs native packages through mise; host tests use nextest](../../documentation/decisions/0010-ci-packages-and-nextest.md)
- [0011.  Native UI work goes through the headless Debug transport](../../documentation/decisions/0011-headless-debug-workflow.md)
- [0013.  CI and releases run only locked or tagged revisions](../../documentation/decisions/0013-locked-revisions-in-ci.md)
- [0016.  Device nodes and boot executables in memory, not in flash](../../documentation/decisions/0016-devices-in-memory.md)
- [0030.  Boot directly into one startup application](../../documentation/decisions/0030-startup-application.md)
- [0032.  Time sources per platform: build date, time zone, network time, real-time clock](../../documentation/decisions/0032-time-sources.md)
- [0035.  mold linker for host Linux builds](../../documentation/decisions/0035-mold-linker.md)
- [0040. Task and executor activity metrics in native and embedded examples](../../documentation/decisions/0040-executor-activity-metrics.md)
- [0064. Seed Story Writer in the browser and native images](../../documentation/decisions/0064-seed-story-writer-in-browser-and-native-images.md)
- [0103. Run the desktop program on Windows and macOS](../../documentation/decisions/0103-run-the-desktop-program-on-windows-and-macos.md)
- [0104. Share the startup steps of the headless Cortex-M boards](../../documentation/decisions/0104-share-the-startup-of-the-cortex-m-boards.md)
