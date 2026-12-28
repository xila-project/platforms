# Development tools

Helper scripts for working on Xila boards from a host computer. The Python
tools are standard library only, run with Python 3 and are executable
directly; pass the board's serial device explicitly, for example
`/dev/ttyUSB0`; none of them has a default device path.

The build and flash helpers (`build_espressif_image.sh`,
`build_esp32c6_sdk_images.sh`, `install_espressif_emulator.sh`,
`espressif_smoke.py`) are driven by the `mise` tasks documented in the
[repository README](../../README.md); the board helpers below are run by
hand against real hardware.

The cross-repository integration workflow calls `local_overrides.py`, and the
repository README shows how to run it by hand. No task or workflow calls the
next two helpers. Run them from the repository root. The first one checks the
Espressif drivers for each chip that you name, or for every chip. The second one
writes the GPIO line tables of the drivers again:

```sh
tools/dev/check_espressif.sh esp32c3
uv run --script tools/dev/generate_espressif_pins.py /path/to/esp-metadata-generated-X.Y.Z
```

`build_information.sh` is not run by hand: the `[env]` templates of
`mise.toml` call it to export `XILA_BUILD_COMMIT` (the short commit of HEAD,
with a `-dirty` suffix on local changes) and `SOURCE_DATE_EPOCH` (the commit
time of HEAD, unless the caller set it) for every task, so that builds carry
the build date and commit that Core's `about` module and the Settings
application show.

`board_identity.py` is not run by hand: each firmware build evaluates its output,
which sets `XILA_BOARD` and `XILA_FLASH_LAYOUT` for the console responder
([decision 0118](../../documentation/decisions/0118-identify-the-board-and-its-flash-layout.md)).
A new build task of a Cortex-M board must do the same. `build_espressif_image.sh`
does it for the Espressif boards.

`path_remapping.py` is not run by hand: the firmware builds call it for the
compiler flags that keep local source paths out of the image
([decision 0050](../../documentation/decisions/0050-stable-source-path-remapping.md)).

## Board serial helpers

Both helpers talk to the board's UART console (115200 baud, 8N1, raw) over a
USB-to-UART bridge on the host, using only the standard library (`termios`), no
pyserial or other dependency. Each helper restores the port's settings when it
exits. Linux only.

### `serial_shell.py` - run commands in the board's serial shell

Logs in on the board's serial console with `--user` and the password read from
`--password-file` (one line). Then it sends the lines read from standard input
to the board's shell, one per line. The line `<empty>` sends an empty line, for
prompts that take no input. The transcript of everything the board prints is
written to standard output with ANSI escape sequences stripped. The password is
redacted from it. Redaction hides exact matches of the password text only.

```sh
python3 tools/dev/serial_shell.py --user alice --password-file alice-password.txt /dev/ttyUSB0 <<'COMMANDS'
whoami
COMMANDS
```

A fresh image has no account. The console prints `No account exists. Create an
account.`, then asks `User name: `, `New password: ` and `Confirm the new
password: `. The helper answers those with `--user` and the password file. The
first account's primary group is its own private group, and it also gets
membership in the `sudo` group. On a device with an existing account, the
console asks `User name: ` and `Password: ` and the helper answers those.
Start the helper before the board prints the user name prompt. If the board has
already printed that prompt before the port opens, reset the board with the
port open.

### Reset a board and capture its boot log

nanoflash resets the board through its bootloader and then prints what the
board sends. Give the manifest of the board and its port:

```sh
nanoflash monitor --board examples/boards/wt32-sc01/manifest.toml \
  --port /dev/ttyUSB0 --reset --timeout 5s
```

nanoflash opens the port again after the reset, so the first bytes of the ROM
boot log can be lost.

### Provision Wi-Fi with `provision_wifi.py`

This helper needs firmware built with the `wifi-command` feature and English
serial prompts. On the WT32-SC01 Plus, pass `--features wifi-command` to the
firmware build. The helper detects first-account setup and confirms the new
password when required. It starts a root shell with `sudo` and uses `wifi connect` to
join the network. The Wi-Fi driver saves the profile on a successful connection.

```sh
python3 tools/dev/provision_wifi.py --password-file account-password.txt /dev/ttyUSB0 network-name.txt passphrase.txt
```

Start the helper before the board prints the user name prompt. If the board has
already printed that prompt before the port opens, reset the board with the
port open.
Pass `--user NAME` to choose the account name. The default is `administrator`.
Use `--first-login` to require a fresh image, or `--already-root` to use an
existing root shell. Use an empty passphrase file for an open network.
If the network is open and the passphrase file is not empty, the helper runs
`wifi forget` and reports an error. Examine the network name in that case.

The helper sends passwords only after matching the corresponding prompts.
It reports the result without printing the serial transcript. New profiles
use DHCP. The profile in `/configuration/system/wifi.json` holds no address. See
[Platforms issue 355](https://github.com/xila-project/platforms/issues/355)
about static IPv4 provisioning.
