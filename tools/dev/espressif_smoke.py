"""Boot a merged ESP32 flash image in Espressif's QEMU and check the boot log.

    espressif_smoke.py [--chip esp32s3|esp32c6] QEMU FLASH_IMAGE RUNS_DIRECTORY

Each run gets its own directory under RUNS_DIRECTORY holding a private copy of the
image (the firmware formats its LittleFS partition), `uart.log` and `qemu.log`.
The ESP32-S3 (Xtensa) run also logs in, checks hexdump output for a file in
the user's home, and keeps the LVGL frame in `screen.ppm` and `screen.png`.
The ESP32-C6 run stops at the login prompt. Without an entropy source, the
firmware cannot create the default account.
"""

import argparse
import asyncio
from contextlib import suppress
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zlib

BOOT_TIMEOUT = 60
SHELL_TIMEOUT = 120
RNG_MARKER = "Random generator works"
NATIVE_MARKER = "Xila: native executable memory self-test passed"
LVGL_MARKER = "Xila: LVGL frame flushed"
STACK_MARKER = "Xila: main stack high-water"
LOGIN_MARKER = "User name:"
SHELL_PROMPT = re.compile(r"administrator@xila:[^\r\n]*\$ ")
# Password that the first login gives to the seeded administrator account of
# the emulator flash image, which is discarded after the run.
FIRST_PASSWORD = b"smoke-password"
ANSI_ESCAPE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
# Each marker must appear in this order: the smoke check fails on the first one
# that is missing, so the failing boot stage is named.
MARKERS = [
    "Xila ESP32 startup",
    NATIVE_MARKER,
    "Xila: LittleFS mounted",
    RNG_MARKER,
    LVGL_MARKER,
    "Xila heap: ",
    STACK_MARKER,
    LOGIN_MARKER,
]
WIDTH, HEIGHT = 160, 120


class SmokeError(Exception):
    pass


def check_markers(log, chip):
    plain = ANSI_ESCAPE.sub("", log)
    lines = plain.splitlines()
    position = 0
    for marker in MARKERS:
        # The C6 machine lacks the RNG register and virtual RGB panel.
        if chip == "esp32c6" and marker in (RNG_MARKER, LVGL_MARKER):
            continue
        try:
            position = next(i for i in range(position, len(lines)) if marker in lines[i]) + 1
        except StopIteration:
            raise SmokeError(f"missing boot marker {marker!r}") from None
    heap = re.search(r"Xila heap: (\d+) bytes used, (\d+) free, (\d+) total", plain)
    if heap is None:
        raise SmokeError("malformed heap statistics line")
    used, free, total = map(int, heap.groups())
    if used + free != total or used == 0:
        raise SmokeError(f"inconsistent heap statistics: {used} used + {free} free != {total}")
    print(f"Heap after boot: {used} bytes used, {free} free, {total} total", flush=True)
    stack = re.search(r"Xila: main stack high-water (\d+) of (\d+) bytes", plain)
    if stack is None:
        raise SmokeError("malformed main stack high-water line")
    used, total = map(int, stack.groups())
    if not 0 < used < total:
        raise SmokeError(f"invalid main stack reading: {used} of {total} bytes")


async def capture_screen(screen):
    # A relative path keeps the Unix socket name within its length limit.
    reader, writer = await asyncio.open_unix_connection("qmp.sock")
    try:
        if "QMP" not in json.loads(await reader.readline()):
            raise SmokeError("missing QEMU monitor greeting")
        for command in (
            {"execute": "qmp_capabilities"},
            {"execute": "screendump", "arguments": {"filename": str(screen)}},
        ):
            writer.write(json.dumps(command).encode() + b"\n")
            await writer.drain()
            while True:
                line = await reader.readline()
                if not line:
                    raise SmokeError(f"QEMU monitor closed during {command['execute']}")
                reply = json.loads(line)
                if "error" in reply:
                    raise SmokeError(
                        f"QEMU monitor {command['execute']}: {reply['error']['desc']}"
                    )
                if "return" in reply:
                    break
    finally:
        writer.close()


def screendump(directory, deadline):
    """Capture the virtual panel through the QEMU monitor within the boot deadline."""
    screen = directory / "screen.ppm"
    try:
        remaining = deadline - time.monotonic()
        asyncio.run(asyncio.wait_for(capture_screen(screen), timeout=remaining))
    except TimeoutError:
        raise SmokeError("timed out capturing the frame from the QEMU monitor") from None
    except (OSError, ValueError) as error:
        raise SmokeError(f"could not capture the frame from the QEMU monitor: {error}") from error
    return screen


def png_chunk(kind, payload):
    body = kind + payload
    return struct.pack(">I", len(payload)) + body + struct.pack(">I", zlib.crc32(body))


def check_frame(screen):
    """Reject a blank frame, and keep a PNG copy of the capture for viewers."""
    with screen.open("rb") as ppm:
        magic, size, depth = (ppm.readline().split() for _ in range(3))
        pixels = ppm.read()
    if (magic, size, depth) != ([b"P6"], [b"%d" % WIDTH, b"%d" % HEIGHT], [b"255"]):
        raise SmokeError(f"expected a {WIDTH}x{HEIGHT} P6 frame, got {magic} {size} {depth}")
    if len(pixels) != WIDTH * HEIGHT * 3:
        raise SmokeError(f"truncated frame: {len(pixels)} bytes")
    if len(set(pixels)) < 4:
        raise SmokeError("the virtual panel is blank: LVGL's frame never reached it")
    rows = b"".join(b"\0" + pixels[y * WIDTH * 3:(y + 1) * WIDTH * 3] for y in range(HEIGHT))
    png = (b"\x89PNG\r\n\x1a\n"
           + png_chunk(b"IHDR", struct.pack(">IIBBBBB", WIDTH, HEIGHT, 8, 2, 0, 0, 0))
           + png_chunk(b"IDAT", zlib.compress(rows)) + png_chunk(b"IEND", b""))
    screen.with_suffix(".png").write_bytes(png)
    print(f"Captured the {WIDTH}x{HEIGHT} LVGL frame: {screen.with_suffix('.png')}", flush=True)


def stop(emulator, failed):
    """Stop QEMU, killing it if it ignores the termination request.

    A killed process only exits once its pending disk input and output finish,
    which can take a while on a loaded machine, so the wait after the kill is
    long. If QEMU still has not exited, that fails the run only when the boot
    checks passed, so it never hides the original failure.
    """
    if emulator.poll() is not None:
        return
    emulator.terminate()
    try:
        emulator.wait(timeout=10)
        return
    except subprocess.TimeoutExpired:
        emulator.kill()
    try:
        emulator.wait(timeout=60)
    except subprocess.TimeoutExpired as error:
        if not failed:
            raise SmokeError(f"QEMU (process {emulator.pid}) did not exit after being killed") from error
        print(f"QEMU (process {emulator.pid}) did not exit after being killed", file=sys.stderr)


def wait_for_uart(emulator, uart, marker, deadline, start=0):
    """Return the text before the marker and the position after it."""
    while time.monotonic() < deadline:
        log = ANSI_ESCAPE.sub("", uart.read_text(errors="replace"))
        if "Xila panic:" in log:
            raise SmokeError("the firmware panicked")
        if match := marker.search(log, start):
            return log[:match.start()], match.end()
        if emulator.poll() is not None:
            raise SmokeError(f"QEMU exited with {emulator.returncode} before {marker.pattern!r}")
        time.sleep(0.2)
    raise SmokeError(f"timed out waiting for {marker.pattern!r} on UART")


def check_hexdump(emulator, uart, deadline, position):
    def send(line):
        try:
            emulator.stdin.write(line + b"\r")
            emulator.stdin.flush()
        except BrokenPipeError as error:
            raise SmokeError("QEMU closed the UART input during the hexdump check") from error

    send(b"administrator")
    _, position = wait_for_uart(emulator, uart, re.compile("Password:"), deadline, position)
    # The seeded account has no password: the first login sets one before
    # the session starts.
    send(b"")
    _, position = wait_for_uart(emulator, uart, re.compile("New password:"), deadline, position)
    send(FIRST_PASSWORD)
    _, position = wait_for_uart(emulator, uart, re.compile("Confirm the new password:"), deadline, position)
    send(FIRST_PASSWORD)
    _, position = wait_for_uart(emulator, uart, SHELL_PROMPT, deadline, position)
    send(b"echo Xila > /users/administrator/hexdump.txt")
    _, position = wait_for_uart(emulator, uart, SHELL_PROMPT, deadline, position)
    send(b"hexdump -c 5 /hexdump.txt")
    output, _ = wait_for_uart(emulator, uart, SHELL_PROMPT, deadline, position)
    rows = [line for line in output[position:].splitlines() if line.startswith("000000")]
    expected = ["00000000  58 69 6c 61 0a  |Xila.|"]
    if rows != expected:
        raise SmokeError(f"hexdump returned {rows!r}, expected {expected!r}")
    print("Verified hexdump output for the file in the user's home", flush=True)


def run(chip, qemu, image, runs, expect_wifi_profile=False):
    # Espressif QEMU exposes the virtual RGB panel on the S3 machine.
    check_display = chip == "esp32s3"
    runs.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix=f"{chip}.", dir=runs))
    print(f"Emulator artifacts: {directory}", flush=True)
    flash = directory / "flash.bin"
    shutil.copyfile(image, flash)
    uart = directory / "uart.log"
    os.chdir(directory)
    command = [
        qemu, "-M", chip, "-display", "none", "-monitor", "none", "-nic", "none",
        "-no-reboot", "-serial", "stdio",
        # The flash copy is thrown away after the run, so QEMU never has to flush
        # it: an exit then does not wait on the disk when the machine is busy.
        "-drive", f"file={flash},if=mtd,format=raw,cache=unsafe",
    ]
    if check_display:
        command += ["-qmp", "unix:qmp.sock,server=on,wait=off"]
    deadline = time.monotonic() + BOOT_TIMEOUT
    with (directory / "qemu.log").open("wb") as diagnostics, uart.open("wb") as serial_log:
        emulator = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=serial_log,
                                    stderr=diagnostics)
        failed = True
        try:
            before_login, position = wait_for_uart(emulator, uart, re.compile(LOGIN_MARKER), deadline)
            log = before_login + LOGIN_MARKER
            check_markers(log, chip)
            if expect_wifi_profile:
                profile_position = log.find("Wi-Fi: station profile loaded")
                failure_position = log.find("Wi-Fi: startup failed")
                login_position = log.find(LOGIN_MARKER)
                if not 0 <= profile_position < failure_position < login_position:
                    raise SmokeError("valid Wi-Fi profile did not take the unavailable-radio path")
                if WIFI_TEST_NAME.decode() in log:
                    raise SmokeError("the Wi-Fi name appeared in the boot log")
            if check_display:
                check_frame(screendump(directory, deadline))
                if not expect_wifi_profile:
                    # File writes can take longer than boot on a loaded host.
                    shell_deadline = time.monotonic() + SHELL_TIMEOUT
                    check_hexdump(emulator, uart, shell_deadline, position)
            failed = False
        except BaseException:
            sys.stdout.write(uart.read_text(errors="replace") if uart.exists() else "")
            print(f"{chip} smoke failed; see {directory}", file=sys.stderr)
            raise
        finally:
            try:
                stop(emulator, failed)
            finally:
                # Closing the pipe can flush bytes that QEMU did not read.
                with suppress(BrokenPipeError):
                    emulator.stdin.close()
    sys.stdout.write(uart.read_text(errors="replace"))
    return flash


WIFI_TEST_NAME = b"QEMU smoke fixture"
ESP32_S3_STORAGE_OFFSET = 0x360000
ESP32_S3_STORAGE_LENGTH = 0x0A0000


def add_wifi_profile(image, destination):
    """Install a valid, synthetic open-network profile into the first boot's LittleFS."""
    from littlefs import LittleFS, UserContext

    data = bytearray(image.read_bytes())
    offset = ESP32_S3_STORAGE_OFFSET
    if len(data) != offset + ESP32_S3_STORAGE_LENGTH:
        raise SmokeError("ESP32-S3 emulator flash does not match the test partition layout")
    storage = UserContext(buffer=data[offset:])
    filesystem = LittleFS(
        context=storage, block_size=4096, block_count=ESP32_S3_STORAGE_LENGTH // 4096,
        read_size=256, prog_size=256, cache_size=256, lookahead_size=16,
    )
    path = "/configuration/system/wifi"
    with filesystem.open(path, "wb") as profile:
        profile.write(WIFI_TEST_NAME + b"\n\n")
    # Core's LittleFS attribute 1 contains the inode, four timestamps, root
    # owner/group, mode 0600, regular file kind and its reserved byte.
    filesystem.setattr(path, 1, struct.pack("<5Q3H2B", 0x100000, 0, 0, 0, 0, 0, 0, 0o600, 1, 0))
    filesystem.unmount()
    data[offset:] = storage.buffer
    destination.write_bytes(data)
    return destination


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--chip", choices=("esp32s3", "esp32c6"), default="esp32s3")
    parser.add_argument("qemu", type=Path)
    parser.add_argument("image", type=Path)
    parser.add_argument("runs", type=Path)
    args = parser.parse_args()
    try:
        qemu = str(args.qemu.resolve())
        runs = args.runs.resolve()
        flash = run(args.chip, qemu, args.image.resolve(), runs)
        if args.chip == "esp32s3":
            provisioned = add_wifi_profile(flash, flash.with_name("flash-with-wifi-profile.bin"))
            run(args.chip, qemu, provisioned, runs, expect_wifi_profile=True)
    except SmokeError as error:
        print(f"{args.chip} smoke check failed: {error}", file=sys.stderr)
        sys.exit(1)
