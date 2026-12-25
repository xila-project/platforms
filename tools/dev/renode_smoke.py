"""Boot the STM32F746G-DISCO firmware in Renode and check two sessions.

    renode_smoke.py [--stack-overflow | --code-store] RENODE FIRMWARE_ELF RUNS_DIRECTORY

The first boot formats the QSPI flash, creates the account and writes a file.
The shell then reboots the board, and the second session reads the file back.
The run keeps `uart.log` and `renode.log` in RUNS_DIRECTORY.

With `--stack-overflow`, the firmware is a build with the `test-stack-overflow`
feature, which overflows the main stack at the start. The check then waits for
the report of the stack guard.

With `--code-store`, the firmware is a build with the `test-code-store` feature.
It resets the board in the middle of the first installation of a program. The
check waits for the installation after the reset, then for the program that runs
from the flash, in both sessions.
"""

import argparse
from contextlib import suppress
from pathlib import Path
import re
import socket
import subprocess
import sys
import threading
import time

from espressif_smoke import (
    LOGIN_MARKER,
    SHELL_PROMPT,
    SmokeError,
    login,
    send_line,
    wait_for_uart,
)

SCRIPTS = Path(__file__).resolve().parent / "renode"
BOARD = "stm32f746g-discovery"
TIMEOUT = 180
# The internal SRAM alone is 320 KiB: a larger free heap comes from the SDRAM.
MINIMUM_FREE_HEAP = 8 * 1024 * 1024
FILE = b"/users/administrator/smoke.txt"
CONTENT = "Xila keeps this file"
PANIC = "Xila panic:"
STACK_OVERFLOW = re.compile(
    r"Xila panic: memory management fault: main stack overflow \(access at (0x[0-9a-f]+)\)"
)
# The main stack starts at the bottom of the SRAM. The guard region covers the
# 32 KiB below it.
SRAM = 0x2000_0000
STACK_GUARD = range(SRAM - 32 * 1024, SRAM)


class Emulator:
    """A Renode process, with the input of its console as `stdin`."""

    def __init__(self, process, port, deadline):
        self.process = process
        while True:
            try:
                self.connection = socket.create_connection(("127.0.0.1", port), timeout=1)
                break
            except OSError:
                if process.poll() is not None or time.monotonic() > deadline:
                    raise SmokeError("Renode did not open the console") from None
                time.sleep(0.2)
        self.connection.settimeout(None)
        self.stdin = self.connection.makefile("wb")
        # The output also goes to a file: discard it here.
        threading.Thread(target=self.drain, daemon=True).start()

    def drain(self):
        with suppress(OSError):
            while self.connection.recv(4096):
                pass

    def poll(self):
        return self.process.poll()

    @property
    def returncode(self):
        return self.process.returncode


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def check_file(emulator, uart, deadline, position):
    send_line(emulator, b"cat " + FILE)
    output, end = wait_for_uart(emulator, uart, SHELL_PROMPT, deadline, position)
    if CONTENT not in output[position:]:
        raise SmokeError(f"the file does not hold {CONTENT!r}")
    return end


def check_code_store(emulator, uart, deadline, position, state):
    """Waits until the program ran from the code store."""
    for message in (state, r"\d+ bytes in flash, \d+ bytes of heap, status 97\b"):
        _, position = wait_for_uart(
            emulator, uart, re.compile(f"Code store test: {message}"), deadline, position
        )
    messages = re.findall("Code store test: .*", uart.read_text(errors="replace"))
    print(*messages, sep="\n", flush=True)
    return position


def check(emulator, uart, deadline, code_store=False):
    position = 0
    if code_store:
        _, position = wait_for_uart(
            emulator, uart, re.compile("Code store test: reset"), deadline
        )
        position = check_code_store(
            emulator, uart, deadline, position, "installed generation 1"
        )
    _, position = wait_for_uart(emulator, uart, re.compile(LOGIN_MARKER), deadline, position)
    boot = uart.read_text(errors="replace")
    heap = re.search(r"formatted: true\); heap: \d+ bytes used, (\d+) free", boot)
    if heap is None:
        raise SmokeError("the first boot did not format the QSPI flash")
    if int(heap.group(1)) < MINIMUM_FREE_HEAP:
        raise SmokeError(f"the SDRAM is not in the heap: {heap.group(1)} bytes free")
    position = login(emulator, uart, deadline, position, first_login=True)
    send_line(emulator, f"echo {CONTENT} > ".encode() + FILE)
    _, position = wait_for_uart(emulator, uart, SHELL_PROMPT, deadline, position)
    position = check_file(emulator, uart, deadline, position)
    print("First session: formatted, account created, file written", flush=True)

    send_line(emulator, b"reboot")
    _, position = wait_for_uart(
        emulator, uart, re.compile(r"formatted: false\)"), deadline, position
    )
    if code_store:
        position = check_code_store(emulator, uart, deadline, position, "found generation 1")
    _, position = wait_for_uart(emulator, uart, re.compile(LOGIN_MARKER), deadline, position)
    position = login(emulator, uart, deadline, position, first_login=False)
    check_file(emulator, uart, deadline, position)
    print("Second session: the account and the file survived the reboot", flush=True)


def check_stack_overflow(emulator, uart, deadline):
    while time.monotonic() < deadline:
        log = uart.read_text(errors="replace")
        start = log.find(PANIC)
        end = log.find("\n", start)
        if start >= 0 and end >= 0:
            report = log[start:end].strip()
            match = STACK_OVERFLOW.fullmatch(report)
            if match is None:
                raise SmokeError(f"expected a stack overflow report, got {report!r}")
            address = int(match.group(1), 16)
            if address not in STACK_GUARD:
                raise SmokeError(f"the overflow faulted at {address:#010x}, outside the guard")
            print(f"The stack overflow faulted in the guard at {address:#010x}", flush=True)
            return
        if emulator.poll() is not None:
            raise SmokeError(f"Renode exited with {emulator.returncode}")
        time.sleep(0.2)
    raise SmokeError("timed out waiting for the stack overflow report")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    test = parser.add_mutually_exclusive_group()
    test.add_argument(
        "--stack-overflow", action="store_true",
        help="check the stack guard of a `test-stack-overflow` build",
    )
    test.add_argument(
        "--code-store", action="store_true",
        help="check the code store of a `test-code-store` build",
    )
    parser.add_argument("renode", type=Path)
    parser.add_argument("firmware", type=Path)
    parser.add_argument("runs", type=Path)
    arguments = parser.parse_args()

    runs = arguments.runs.resolve()
    runs.mkdir(parents=True, exist_ok=True)
    uart = runs / "uart.log"
    # Renode appends a number to the name of an existing file.
    uart.unlink(missing_ok=True)
    port = free_port()
    variables = {
        "platform": f"@{SCRIPTS / BOARD}.repl",
        "firmware": f"@{arguments.firmware.resolve()}",
        "port": str(port),
        "console": f"@{uart}",
    }
    commands = [f"${name}={value}" for name, value in variables.items()]
    commands.append(f"include @{SCRIPTS / BOARD}.resc")
    deadline = time.monotonic() + TIMEOUT
    with (runs / "renode.log").open("w") as log:
        process = subprocess.Popen(
            [arguments.renode, "--disable-gui", "--plain", "--port", "-1",
             "--execute", "; ".join(commands)],
            cwd=runs, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
        )
        try:
            emulator = Emulator(process, port, deadline)
            while not uart.exists():
                if process.poll() is not None or time.monotonic() > deadline:
                    raise SmokeError("Renode did not create the console log")
                time.sleep(0.2)
            if arguments.stack_overflow:
                check_stack_overflow(emulator, uart, deadline)
            else:
                check(emulator, uart, deadline, arguments.code_store)
        except SmokeError as error:
            print(f"Renode smoke test failed: {error}. Logs are in {runs}", file=sys.stderr)
            if uart.exists():
                print(uart.read_text(errors="replace")[-4000:], file=sys.stderr)
            return 1
        finally:
            process.kill()
            process.wait()
    return 0


if __name__ == "__main__":
    sys.exit(main())
