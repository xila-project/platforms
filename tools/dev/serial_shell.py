#!/usr/bin/env python3
"""Drive a Xila board's serial command-line shell: log in, then run commands.

The tool logs in with the account given by --user and the password read from
--password-file. Then it sends the lines read from standard input, one per line.
The line `<empty>` sends an empty line, for prompts that take no input.
Everything the board prints is written to standard output with ANSI escape
sequences stripped. The password is redacted from the transcript. Redaction
replaces exact matches of the password text only; it
does not hide altered or partial echoes of it.

    python3 tools/dev/serial_shell.py --user alice --password-file alice-password.txt /dev/ttyUSB0 <<'COMMANDS'
    whoami
    COMMANDS

A fresh image has no account. The console prints `No account exists. Create an
account.`, then asks `User name: `, `New password: ` and `Confirm the new
password: `. The tool answers those with --user and the password file. The
first account's primary group is its own private group, and it also gets
membership in the `sudo` group. On a device with an existing account, the
console asks `User name: ` and `Password: ` and the tool answers those. For
Wi-Fi provisioning, use provision_wifi.py to keep the serial transcript out of
the tool output.

Standard library only, Python 3. The serial device has no default: pass the
board's console port explicitly.
"""

import argparse
import contextlib
import os
import re
import select
import sys
import termios
import time
from pathlib import Path

BAUD_RATE = termios.B115200
# Control sequence introducer: parameter bytes (including private markers such
# as "?"), intermediate bytes, then the final byte.
ANSI_ESCAPE_SEQUENCE = re.compile(rb"\x1b\[[0-?]*[ -/]*[@-~]")
EMPTY_LINE = "<empty>"
REDACTED = "********"
USER_PROMPT = r"User name: "
LOGIN_PASSWORD = r"(?:^|[\r\n])Password: "
NEW_PASSWORD = r"(?:^|[\r\n])New password: "
CONFIRM_PASSWORD = r"Confirm the new password: "
SHELL_PROMPT = r"[^\r\n]+@[^\r\n]+:[^\r\n]*\$ "


class ShellError(Exception):
    """The device did not reach the expected prompt or state."""


@contextlib.contextmanager
def open_raw_port(port):
    """Open the serial device in raw mode at the console baud rate.

    The device's original settings are restored, and the device is closed,
    when the block exits, whether it exits normally or by an error.
    """
    descriptor = os.open(port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        original = termios.tcgetattr(descriptor)
        attributes = list(original)
        attributes[0] = 0  # input flags
        attributes[1] = 0  # output flags
        # HUPCL stays set so that the last close releases RTS and DTR.
        attributes[2] = termios.CS8 | termios.CREAD | termios.CLOCAL | termios.HUPCL
        attributes[3] = 0  # local flags: raw mode
        attributes[4] = attributes[5] = BAUD_RATE
        attributes[6] = list(original[6])  # copied, so the original settings stay untouched
        attributes[6][termios.VMIN] = 0  # reads never block; select() does the waiting
        attributes[6][termios.VTIME] = 0
        termios.tcsetattr(descriptor, termios.TCSANOW, attributes)
        try:
            yield descriptor
        finally:
            termios.tcsetattr(descriptor, termios.TCSANOW, original)
    finally:
        os.close(descriptor)


def read_for(descriptor, seconds):
    """Read everything the port delivers for the given number of seconds."""
    output = b""
    end = time.time() + seconds
    while time.time() < end:
        ready, _, _ = select.select([descriptor], [], [], 0.1)
        if ready:
            try:
                output += os.read(descriptor, 4096)
            except BlockingIOError:
                pass
    return output


def send(descriptor, line, wait=1.5):
    """Send one command line, carriage return terminated, and read the reply."""
    for character in (line + "\r").encode():
        deadline = time.time() + 10
        while True:
            try:
                os.write(descriptor, bytes([character]))
                break
            except BlockingIOError:
                if time.time() > deadline:
                    raise
                time.sleep(0.05)
        time.sleep(0.004)
    return read_for(descriptor, wait)


def strip_ansi_sequences(transcript):
    """Decode a raw transcript without ANSI escape sequences."""
    return ANSI_ESCAPE_SEQUENCE.sub(b"", transcript).decode(errors="replace")


def redact(text, password):
    """Replace every exact match of the password in a transcript.

    Only exact text matches are hidden; altered or partial echoes of the
    password stay visible.
    """
    return text.replace(password, REDACTED) if password else text


def read_secret(path, description):
    """Read one printable line from a file without including it in errors."""
    try:
        with path.open(encoding="utf-8-sig", newline="") as stream:
            value = stream.read()
        if value.endswith("\n"):
            value = value[:-1].removesuffix("\r")
    except (UnicodeDecodeError, OSError):
        raise ShellError(f"Cannot read the {description} file.") from None
    if value and not value.isprintable():
        raise ShellError(f"The {description} file must contain one printable line.")
    return value


def wait_for_prompt(descriptor, response, prompts, timeout=15, limit=1024):
    """Wait until the console shows one of the prompts.

    Return the index of the prompt and what arrived since `response`. Before
    each new read, only the last `limit` bytes stay; None keeps all of them.
    The received bytes never appear in an error message.
    """
    patterns = [re.compile(pattern + r"\Z") for pattern in prompts]
    transcript = response
    deadline = time.monotonic() + timeout
    while True:
        # The interactive line editor also writes ESC 7 to save the cursor.
        text = strip_ansi_sequences(transcript).replace("\x1b7", "")
        for index, pattern in enumerate(patterns):
            if pattern.search(text):
                return index, transcript
        if time.monotonic() >= deadline:
            raise ShellError("The serial console did not reach the expected prompt.")
        transcript = (transcript[-limit:] if limit else transcript) + read_for(descriptor, 0.1)


def check_user_name(user):
    # The same rule as Core's users::names::is_valid_user_name: an ASCII
    # letter, then up to 31 ASCII letters, digits, "_" or "-".
    if not re.fullmatch(r"[A-Za-z][A-Za-z0-9_-]{0,31}", user):
        raise ShellError("Invalid account name.")


def log_in(descriptor, user, password, timeout=15, require_first=False, limit=1024):
    """Answer the login prompts and return the transcript of the login.

    On a fresh image the console asks for a new password and its confirmation
    and then creates the first account; on a device with an existing account
    it asks for that account's password, which `require_first` refuses. See
    wait_for_prompt for `limit`.
    """

    def expect(response, *prompts):
        return wait_for_prompt(descriptor, response, prompts, timeout, limit)

    _, transcript = expect(read_for(descriptor, 1.0), USER_PROMPT)
    prompt, chunk = expect(send(descriptor, user, 0.5), LOGIN_PASSWORD, NEW_PASSWORD, SHELL_PROMPT)
    transcript += chunk
    if prompt == 2:
        raise ShellError("The first account or login prompt was absent.")
    if prompt == 0 and require_first:
        raise ShellError("An account already exists.")
    if prompt == 1:
        transcript += expect(send(descriptor, password, 0.5), CONFIRM_PASSWORD)[1]
    try:
        prompt, chunk = expect(send(descriptor, password, 0.5), SHELL_PROMPT, USER_PROMPT)
    except ShellError:
        # The login can succeed after the wait. The shell then reads this
        # command, so the session does not stay open.
        send(descriptor, "exit", 0.25)
        raise
    if prompt != 0:
        raise ShellError("The login failed.")
    return transcript + chunk


def run_commands(port, user, password, commands, wait=2.0):
    """Open the port, log in, send each command line and return the transcript."""
    transcript = b""
    with open_raw_port(port) as descriptor:
        transcript += log_in(descriptor, user, password, limit=None)
        for command in commands:
            transcript += send(descriptor, "" if command == EMPTY_LINE else command, wait)
    return transcript


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument(
        "port",
        help="serial device of the board's console, for example /dev/ttyUSB0 (required, no default)",
    )
    parser.add_argument(
        "--user",
        required=True,
        help="account name to log in with, or to create on a fresh image",
    )
    parser.add_argument(
        "--password-file",
        type=Path,
        required=True,
        help="file holding the account password, one line; it is never printed",
    )
    arguments = parser.parse_args()
    try:
        check_user_name(arguments.user)
        password = read_secret(arguments.password_file, "account password")
        if not password:
            raise ShellError("The account password must not be empty.")
        commands = sys.stdin.read().splitlines()
        transcript = run_commands(arguments.port, arguments.user, password, commands)
    except ShellError as error:
        sys.exit(f"error: {error}")
    except OSError:
        sys.exit("error: serial input or output failed.")
    sys.stdout.write(redact(strip_ansi_sequences(transcript), password))


if __name__ == "__main__":
    main()
