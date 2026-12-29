#!/usr/bin/env python3
"""Join a Wi-Fi network through the board's serial shell.

The firmware must include the wifi command and use English prompts.
The tool creates the first account when the console asks for a new
password. It uses sudo to start a root shell, then runs wifi connect.
The driver saves the network after it connects.

    python3 tools/dev/provision_wifi.py --password-file account-password.txt /dev/ttyUSB0 network-name.txt passphrase.txt

Read each secret from its own file. An empty passphrase file selects an
open network. The tool does not print the serial transcript.
"""

import argparse
import string
import sys
from pathlib import Path

from serial_shell import (
    SHELL_PROMPT, ShellError, check_user_name, log_in, open_raw_port, read_secret, send, wait_for_prompt,
)

ROOT_SHELL = "/system/executables/command_line_shell"
SUDO_PASSWORD = r"\[sudo\] Password for [^\r\n]+: "
WIFI_PASSWORD = r"(?:^|[\r\n])Password for [^\r\n]+: "
CONNECTION_MARKER = "XILA_WIFI_CONNECTED"


def valid_passphrase(value):
    return (
        not value
        or (8 <= len(value) <= 63 and value.isascii() and value.isprintable())
        or (len(value) == 64 and all(character in string.hexdigits for character in value))
    )


def command_succeeded(descriptor):
    """Return whether the previous shell command ended with status 0."""
    # The previous status is expanded before echo runs. Splitting the
    # marker keeps command echo from matching the result.
    response = send(descriptor, "echo $? XILA_WIFI_''CONNECTED", 0.25)
    return wait_for_prompt(
        descriptor, response,
        (r"(?:^|[\r\n])0 " + CONNECTION_MARKER + r"[\r\n]+" + SHELL_PROMPT, SHELL_PROMPT),
    )[0] == 0


def provision(port, user, password, require_first, already_root, network_name, passphrase):
    with open_raw_port(port) as descriptor:
        user_session = False
        root_session = False
        try:
            if not already_root:
                log_in(descriptor, user, password, require_first=require_first)
                user_session = True
                index, _ = wait_for_prompt(
                    descriptor, send(descriptor, f"sudo {ROOT_SHELL}", 0.25),
                    (SUDO_PASSWORD, SHELL_PROMPT),
                )
                if index != 0:
                    raise ShellError("The shell did not ask for sudo authentication.")
                wait_for_prompt(descriptor, send(descriptor, password, 0.25), (r"root@[^\r\n]+:\S*\$ ",))
                root_session = True

            # Construct one single-quoted Xila argument even when the name contains
            # a quote. The password only goes to the hidden input prompt.
            name = "'" + network_name.replace("'", "'\\''") + "'"
            prompt, _ = wait_for_prompt(
                descriptor, send(descriptor, f"wifi -- connect {name}", 0.25),
                (WIFI_PASSWORD, SHELL_PROMPT), timeout=80,
            )
            if prompt == 0:
                wait_for_prompt(
                    descriptor, send(descriptor, passphrase, 0.25), (SHELL_PROMPT,), timeout=65,
                )
            if not command_succeeded(descriptor):
                raise ShellError("The Wi-Fi command failed.")
            if prompt != 0 and passphrase:
                # The device joined an open network with this name and saved it.
                try:
                    wait_for_prompt(
                        descriptor, send(descriptor, f"wifi -- forget {name}", 0.25),
                        (SHELL_PROMPT,), timeout=65,
                    )
                    removed = command_succeeded(descriptor)
                except ShellError:
                    removed = False
                result = (
                    "The helper removed the saved profile." if removed else
                    "The helper could not remove the saved profile. It can remain on the device."
                )
                raise ShellError(
                    f"The network is open, but the passphrase file is not empty. {result}"
                )
        finally:
            try:
                if root_session:
                    send(descriptor, "exit", 0.25)
            finally:
                if user_session:
                    send(descriptor, "exit", 0.25)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("port", help="serial device of the board's console")
    parser.add_argument("network_name_file", type=Path)
    parser.add_argument("passphrase_file", type=Path)
    parser.add_argument("--user", default="administrator", help="account name to use or create")
    parser.add_argument("--password-file", type=Path, help="file containing the account password")
    parser.add_argument("--first-login", action="store_true", help="require a fresh image")
    parser.add_argument("--already-root", action="store_true", help="skip authentication on a root console")
    arguments = parser.parse_args()
    if arguments.first_login and arguments.already_root:
        parser.error("--first-login cannot be used with --already-root")
    if not arguments.already_root and arguments.password_file is None:
        parser.error("--password-file is required unless --already-root is given")

    try:
        check_user_name(arguments.user)
        password = "" if arguments.already_root else read_secret(arguments.password_file, "account password")
        if not arguments.already_root and not password:
            raise ShellError("The account password must not be empty.")
        network_name = read_secret(arguments.network_name_file, "network name")
        if not 1 <= len(network_name.encode()) <= 32:
            raise ShellError("The network name must contain 1 to 32 bytes.")
        passphrase = read_secret(arguments.passphrase_file, "passphrase")
        if not valid_passphrase(passphrase):
            raise ShellError("Use a WPA2 passphrase or a 64-digit hexadecimal key.")
        provision(arguments.port, arguments.user, password, arguments.first_login, arguments.already_root, network_name, passphrase)
    except ShellError as error:
        sys.exit(f"error: {error}")
    except OSError:
        sys.exit("error: serial input or output failed.")
    print("Wi-Fi connected.")


if __name__ == "__main__":
    main()
