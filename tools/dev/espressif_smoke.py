"""Boot a merged ESP32 flash image in Espressif's QEMU and check the boot log.

    espressif_smoke.py [--chip esp32s3|esp32c3|esp32c6] [--crash-elf ELF]
                       [--sdk-image IMAGE --refused-image IMAGE]
                       QEMU FLASH_IMAGE RUNS_DIRECTORY

Each run gets its own directory under RUNS_DIRECTORY holding a private copy of the
image (the firmware formats its LittleFS partition), `uart.log` and `qemu.log`.
When all runs pass, the check removes the image copies and keeps the other files.
The ESP32-S3 (Xtensa) run also logs in, checks hexdump output for a file in
the user's home, opens a root shell with `sudo` for a Wi-Fi command, and keeps the LVGL frame in `screen.ppm` and `screen.png`.
A second S3 run boots the image of the first run with worst-case hexdump
inputs added, and fails when a logged linked stack high-water mark crosses
the linked stack size of xila-hexdump. A third S3 run adds the Wi-Fi profile.
The ESP32-C3 runs check the login prompt on blank and existing storage.
The ESP32-C6 run stops at the login prompt of a first boot. Without an entropy
source, the first login cannot create an account, so a second C6 run
boots the first run's image with an account seeded into the image and
two native SDK images installed: it logs in, runs the `riscv32imac` example
from the shell and checks that the loader refuses the image that needs an
absent extension.
The crash test checks and keeps the report imported after the software reset.
With --panic-restart, the firmware panics once after the emulator starts. The
test checks that the message is complete and that the firmware then starts
again.
"""

import argparse
import asyncio
from contextlib import suppress
import hashlib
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
SHELL_TIMEOUT = 240
COMMAND_TIMEOUT = 60
RNG_MARKER = "Random generator works"
NATIVE_MARKER = "Xila: native executable memory self-test passed"
FORMAT_MARKER = "Xila: LVGL formatting works"
LVGL_MARKER = "Xila: LVGL frame flushed"
STACK_MARKER = "Xila: main stack high-water"
LOGIN_MARKER = "User name:"
# The boot ROM of the C3 prints this line at each start.
C3_START_MARKER = "ESP-ROM:esp32c3"
SHELL_PROMPT = re.compile(r"administrator@xila:[^\r\n]*\$ ")
ROOT_PROMPT = re.compile(r"root@xila:[^\r\n]*\$ ")
# Password of the smoke account: created interactively on the S3 (which has
# an entropy source) and seeded into the image on the C6 (which has none).
FIRST_PASSWORD = b"smoke-password"
ANSI_ESCAPE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
LINKED_STACK_MARK = re.compile(r"Linked program stack high-water mark: (\d+) / (\d+) bytes")
REPOSITORY = Path(__file__).resolve().parents[2]
# The account seeded into the C6 image, with its identifier and private group;
# the sudo group identifier is fixed by Core's users crate.
C6_ACCOUNT = "administrator"
C6_USER_IDENTIFIER = 1
C6_SUDO_GROUP_IDENTIFIER = 27
# PBKDF2 parameters of Core's authentication: 2,000 rounds over SHA-256, a
# 32-character hexadecimal salt and a 32-byte digest in lowercase hex.
C6_SALT = "0f1e2d3c4b5a69788796a5b4c3d2e1f0"
C6_HASH_ROUNDS = 2000
# The two native SDK images installed next to the account's home, and the shell
# paths and output checked for them.
C6_NATIVE_EXAMPLE = "/users/administrator/hello"
C6_NATIVE_REFUSED = "/users/administrator/hello-zbb"
HELLO_MARKER = "hello from Xila, 0 argument(s)"
ARCHITECTURE_ERROR = "Failed to load native executable (IncompatibleRiscvArchitecture)"
# The pinned QEMU's RISC-V UART model can leave a received line unread (the
# console task is not woken), so lines are resent until the console reacts.
RESEND_SECONDS = 2.0
# Each marker must appear in this order: the smoke check fails on the first one
# that is missing, so the failing boot stage is named.
MARKERS = [
    "Xila ESP32 startup",
    NATIVE_MARKER,
    "Xila: LittleFS mounted",
    RNG_MARKER,
    FORMAT_MARKER,
    LVGL_MARKER,
    "Xila heap: ",
    STACK_MARKER,
    LOGIN_MARKER,
]
WIDTH, HEIGHT = 160, 120
# The panel shows one centered line of dark text on a white screen.
LABEL_ROWS = range(HEIGHT // 2 - 12, HEIGHT // 2 + 12)


class SmokeError(Exception):
    pass


def check_markers(log, chip):
    plain = ANSI_ESCAPE.sub("", log)
    lines = plain.splitlines()
    position = 0
    for marker in MARKERS:
        if chip != "esp32s3" and marker in (RNG_MARKER, FORMAT_MARKER, LVGL_MARKER):
            continue
        if chip == "esp32c3" and marker == NATIVE_MARKER:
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
    reclaimed = re.search(
        r"Xila heap region 1 \(internal SRAM\): \d+ bytes used, \d+ free, (\d+) total",
        plain,
    )
    # The C6 and S3 reserve 48 KiB for native executables. The C3 uses the
    # whole reclaimed region for the heap.
    expected = {
        "esp32c3": 66_320,
        "esp32c6": 16 * 1024,
        "esp32s3": 16 * 1024 + 16,
    }[chip]
    if reclaimed is None or int(reclaimed.group(1)) != expected:
        raise SmokeError(f"expected {expected} bytes of reclaimed internal heap")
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
    """Reject a frame without the label, and keep a PNG copy for viewers."""
    with screen.open("rb") as ppm:
        magic, size, depth = (ppm.readline().split() for _ in range(3))
        pixels = ppm.read()
    if (magic, size, depth) != ([b"P6"], [b"%d" % WIDTH, b"%d" % HEIGHT], [b"255"]):
        raise SmokeError(f"expected a {WIDTH}x{HEIGHT} P6 frame, got {magic} {size} {depth}")
    if len(pixels) != WIDTH * HEIGHT * 3:
        raise SmokeError(f"truncated frame: {len(pixels)} bytes")
    colors = [pixels[index:index + 3] for index in range(0, len(pixels), 3)]
    white = sum(min(color) >= 224 for color in colors)
    label = sum(max(colors[y * WIDTH + x]) < 128 for y in LABEL_ROWS for x in range(WIDTH))
    # The text of the pinned LVGL font has about 300 dark pixels.
    if white < len(colors) * 9 // 10 or label < 100:
        raise SmokeError(
            f"the virtual panel does not show LVGL's frame: {white} of {len(colors)} "
            f"pixels are white and {label} are dark in the label rows"
        )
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


# Every option shape and the error paths of the linked hexdump.
STACK_BATTERY_COMMANDS = [
    "cd /users/administrator",
    "hexdump -c 64 big.bin",
    "hexdump -c 1 big.bin",
    "hexdump -s 100 -n 500 big.bin",
    "hexdump -s 999999 hexdump.txt big.bin",
    "hexdump hexdump.txt big.bin hexdump.txt",
    "hexdump -r hexlong.txt",
    "hexdump -r hexmulti.txt",
    "hexdump -r -s 10 -n 100 hexmulti.txt",
    "hexdump /nonexistent",
    "hexdump -c 65 big.bin",
    "hexdump -n abc",
    "hexdump -z",
    "hexdump -h",
    "hexdump -n 0 big.bin",
    "hexdump -c 64 -s 100 big.bin",
]


def stack_battery_files():
    """The worst-case hexdump inputs, as (file name, bytes) in the user's home."""
    big = bytes((index * 7 + 13) % 256 for index in range(2048))
    long_line = (
        "00000000  " + " ".join(f"{value % 256:02x}" for value in range(6000)) + "\n"
    )
    multi = "".join(
        f"{row * 16:08x}  "
        + " ".join(f"{(row * 16 + column) % 256:02x}" for column in range(16))
        + "\n"
        for row in range(2048)
    )
    return {
        "big.bin": big,
        "hexlong.txt": long_line.encode(),
        "hexmulti.txt": multi.encode(),
    }


def inject_stack_battery(flash):
    """Write the battery input files into the administrator home of the image."""
    from littlefs import LittleFS, UserContext

    data = bytearray(flash.read_bytes())
    offset = ESP32_S3_STORAGE_OFFSET
    if len(data) != offset + ESP32_S3_STORAGE_LENGTH:
        raise SmokeError("ESP32-S3 emulator flash does not match the test partition layout")
    storage = UserContext(buffer=data[offset:])
    filesystem = LittleFS(
        context=storage, block_size=4096, block_count=ESP32_S3_STORAGE_LENGTH // 4096,
        read_size=256, prog_size=256, cache_size=256, lookahead_size=16,
    )
    # The home directory carries the owner and group.
    uid, gid = struct.unpack("<5Q3H2B", filesystem.getattr("/users/administrator", 1))[5:7]
    for name, content in stack_battery_files().items():
        path = f"/users/administrator/{name}"
        with filesystem.open(path, "wb") as file:
            file.write(content)
        filesystem.setattr(path, 1, littlefs_attribute(0, uid, gid, 0o600, 1))
    filesystem.unmount()
    data[offset:] = storage.buffer
    flash.write_bytes(data)
    print("Injected the hexdump stack battery files into the image", flush=True)


def linked_stack_limit():
    """The embedded STACK_SIZE of the locked xila-hexdump crate, in bytes."""
    result = subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1"],
        cwd=REPOSITORY, capture_output=True, text=True,
    )
    if result.returncode != 0:
        raise SmokeError(f"cargo metadata failed: {result.stderr.strip()}")
    metadata = json.loads(result.stdout)
    manifests = [package["manifest_path"] for package in metadata["packages"]
                 if package["name"] == "xila-hexdump"]
    if len(manifests) != 1:
        raise SmokeError(
            f"expected one xila-hexdump package in the lockfile, found {len(manifests)}"
        )
    source = Path(manifests[0]).parent / "src" / "lib.rs"
    match = re.search(
        r'#\[cfg\(target_os = "none"\)\]\s*const STACK_SIZE: usize = (\d+) \* 1024;',
        source.read_text(),
    )
    if match is None:
        raise SmokeError(f"no embedded STACK_SIZE constant in {source}")
    return int(match.group(1)) * 1024


def send_line(emulator, line):
    try:
        emulator.stdin.write(line + b"\r")
        emulator.stdin.flush()
    except BrokenPipeError as error:
        raise SmokeError("QEMU closed the UART input during the hexdump check") from error


def send_paced(emulator, line):
    # The console input ring holds 256 bytes and the UART moves 64-byte
    # chunks: feed longer lines in small pieces so no byte is dropped.
    data = line + b"\r"
    for offset in range(0, len(data), 12):
        try:
            emulator.stdin.write(data[offset:offset + 12])
            emulator.stdin.flush()
        except BrokenPipeError as error:
            raise SmokeError("QEMU closed the UART input during the hexdump check") from error
        time.sleep(0.04)


def login(emulator, uart, deadline, position, first_login):
    send_line(emulator, b"administrator")
    if first_login:
        _, position = wait_for_uart(emulator, uart, re.compile("New password:"), deadline, position)
        send_line(emulator, FIRST_PASSWORD)
        _, position = wait_for_uart(
            emulator, uart, re.compile("Confirm the new password:"), deadline, position
        )
        send_line(emulator, FIRST_PASSWORD)
    else:
        _, position = wait_for_uart(emulator, uart, re.compile("Password:"), deadline, position)
        send_line(emulator, FIRST_PASSWORD)
    _, position = wait_for_uart(emulator, uart, SHELL_PROMPT, deadline, position)
    return position


def check_hexdump(emulator, uart, deadline, position):
    send_line(emulator, b"echo Xila > /users/administrator/hexdump.txt")
    _, position = wait_for_uart(emulator, uart, SHELL_PROMPT, deadline, position)
    send_line(emulator, b"hexdump -c 5 /users/administrator/hexdump.txt")
    output, end = wait_for_uart(emulator, uart, SHELL_PROMPT, deadline, position)
    rows = [line for line in output[position:].splitlines() if line.startswith("000000")]
    expected = ["00000000  58 69 6c 61 0a  |Xila.|"]
    if rows != expected:
        raise SmokeError(f"hexdump returned {rows!r}, expected {expected!r}")
    print("Verified hexdump output for the file in the user's home", flush=True)
    return end


def check_root_shell(emulator, uart, deadline, position):
    """A member of the sudo group opens a root shell and runs a Wi-Fi command.

    The emulator has no radio, so the command stops at the missing interface.
    The same command of the administrator stops at the root check.
    """
    def expect(pattern):
        nonlocal position
        _, position = wait_for_uart(emulator, uart, pattern, deadline, position)

    send_paced(emulator, b"wifi forget smoke")
    expect(re.compile("Only root can change the Wi-Fi network"))
    expect(SHELL_PROMPT)
    send_paced(emulator, b"sudo /applications/executables/command_line_shell")
    expect(re.compile(r"\[sudo\] Password for administrator: "))
    send_line(emulator, FIRST_PASSWORD)
    expect(ROOT_PROMPT)
    send_paced(emulator, b"wifi forget smoke")
    expect(re.compile("No Wi-Fi interface is available"))
    expect(ROOT_PROMPT)
    send_line(emulator, b"exit")
    expect(SHELL_PROMPT)
    print("Verified a Wi-Fi command in the root shell of sudo", flush=True)


def check_linked_stack(emulator, uart, deadline, position, stack_limit):
    """Run the worst-case hexdump battery and check the logged stack peaks.

    Each command gets its own deadline: the battery as a whole can take
    longer than one shell timeout. The input files come from the image.
    """
    mark_start = position
    for command in STACK_BATTERY_COMMANDS:
        send_paced(emulator, command.encode())
        _, position = wait_for_uart(
            emulator, uart, SHELL_PROMPT, time.monotonic() + COMMAND_TIMEOUT, position
        )
        # The console log gate admits one debug message per second during an
        # interactive session: space the runs so each high-water mark passes.
        time.sleep(1.1)
    log = ANSI_ESCAPE.sub("", uart.read_text(errors="replace"))
    marks = [(int(match.group(1)), int(match.group(2)))
             for match in LINKED_STACK_MARK.finditer(log, mark_start)]
    if not marks:
        raise SmokeError("no linked stack high-water mark in the UART log")
    # Without its input files, hexdump uses little stack and the limit proves nothing.
    missing = re.findall(r"hexdump: (\S+): No such file", log[mark_start:])
    if missing != ["/nonexistent"]:
        raise SmokeError(f"hexdump did not find {missing}, expected only /nonexistent")
    for used, size in marks:
        if used > stack_limit:
            raise SmokeError(
                f"a linked hexdump run used {used} bytes of stack, over the {stack_limit}-byte "
                f"STACK_SIZE of xila-hexdump (reserved {size} bytes in this build)"
            )
    worst = max(used for used, _ in marks)
    print(
        f"Verified linked hexdump stack use: {len(marks)} runs, "
        f"worst {worst} of {stack_limit} bytes",
        flush=True,
    )


def line_for_latest_prompt(log):
    """The line to resend for the latest prompt in the log, None at the shell."""
    user = log.rfind(LOGIN_MARKER + " ")
    password = log.rfind("Password: ")
    prompts = list(SHELL_PROMPT.finditer(log))
    prompt = prompts[-1].end() if prompts else -1
    if user > password and user > prompt:
        return C6_ACCOUNT.encode()
    if password > prompt:
        return FIRST_PASSWORD
    return None


def check_native_images(emulator, uart, deadline, position):
    """Log in and run the two native SDK images from the shell.

    The line sent always matches the latest prompt in the log and is resent
    until the console reacts, so a line that lands on the wrong prompt (a
    duplicate of an earlier resend) is recovered on the next round.
    """
    commands = [
        (C6_NATIVE_EXAMPLE, HELLO_MARKER),
        (C6_NATIVE_REFUSED, ARCHITECTURE_ERROR),
    ]
    index = 0
    last_send = 0.0
    while index < len(commands) and time.monotonic() < deadline:
        log = ANSI_ESCAPE.sub("", uart.read_text(errors="replace"))
        if "Xila panic:" in log:
            raise SmokeError("the firmware panicked")
        marker = commands[index][1]
        found = log.find(marker, position)
        if found != -1:
            position = found + len(marker)
            index += 1
            print(f"Native image check passed: {marker}", flush=True)
            continue
        if time.monotonic() - last_send >= RESEND_SECONDS:
            line = line_for_latest_prompt(log)
            if line is None:
                line = commands[index][0].encode()
            send_line(emulator, line)
            last_send = time.monotonic()
        time.sleep(0.2)
    if index < len(commands):
        raise SmokeError(f"timed out waiting for {commands[index][1]!r} from {commands[index][0]}")


def check_panic_restart(log):
    """One complete panic message, then a second start that reaches the login."""
    message = re.search(r"Xila panic: panicked at \S+:\d+:\d+:\s+Panic restart test\r?\n", log)
    if message is None or log.count("Xila panic:") != 1:
        raise SmokeError("the log does not hold one complete panic message")
    if log.count(C3_START_MARKER) != 2:
        raise SmokeError("the firmware did not start exactly two times")
    if not message.end() <= log.rfind(C3_START_MARKER) < log.find(LOGIN_MARKER):
        raise SmokeError("the firmware did not start again after the panic message")
    print("Passed: the panic message is complete and the firmware starts again", flush=True)


def check_crash_import(log):
    """One captured panic, then its report imported before the login."""
    panic_position = log.find("Xila panic: report captured")
    import_position = log.find("Imported crash report 1-kernel.xcr: SoftwareReset")
    login_position = log.find(LOGIN_MARKER)
    if log.count("Xila panic:") != 1 or not 0 <= panic_position < import_position < login_position:
        raise SmokeError("the panic report was not imported after a software reset")


def remove_flash_copies(directories):
    """Remove the flash images of successful runs. The logs and frames stay."""
    for directory in directories:
        for image in directory.glob("flash*.bin"):
            image.unlink()


def run(chip, qemu, image, runs, expect_wifi_profile=False, stack_limit=0, battery=False,
        first_login=False, crash_elf=None, native_images=False, expect_existing_storage=False,
        panic_restart=False):
    # Espressif QEMU exposes the virtual RGB panel on the S3 machine.
    check_display = chip == "esp32s3"
    # The firmware panics once on purpose and starts again.
    restarts = crash_elf is not None or panic_restart
    runs.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix=f"{chip}.", dir=runs))
    print(f"Emulator artifacts: {directory}", flush=True)
    flash = directory / "flash.bin"
    shutil.copyfile(image, flash)
    uart = directory / "uart.log"
    os.chdir(directory)
    command = [
        qemu, "-M", chip, "-display", "none", "-monitor", "none", "-nic", "none",
        "-serial", f"file:{uart}" if restarts else "stdio",
        # The flash copy is thrown away after the run, so QEMU never has to flush
        # it: an exit then does not wait on the disk when the machine is busy.
        "-drive", f"file={flash},if=mtd,format=raw,cache=unsafe",
    ]
    if not restarts:
        command += ["-no-reboot"]
    if check_display:
        command += ["-qmp", "unix:qmp.sock,server=on,wait=off"]
    deadline = time.monotonic() + BOOT_TIMEOUT
    with (directory / "qemu.log").open("wb") as diagnostics, uart.open("wb") as serial_log:
        emulator = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=serial_log,
                                    stderr=diagnostics)
        failed = True
        try:
            if restarts:
                # The software reset boots again. With a crash report, the boot
                # imports the retained report before the login prompt.
                log = ""
                while LOGIN_MARKER not in log:
                    if emulator.poll() is not None:
                        raise SmokeError(
                            f"QEMU exited with {emulator.returncode} before the login prompt appeared"
                        )
                    if time.monotonic() > deadline:
                        raise SmokeError(f"no {LOGIN_MARKER!r} prompt after {BOOT_TIMEOUT} s")
                    time.sleep(0.2)
                    log = ANSI_ESCAPE.sub("", uart.read_text(errors="replace"))
                check_markers(log, chip)
                if panic_restart:
                    check_panic_restart(log)
                else:
                    check_crash_import(log)
            else:
                before_login, position = wait_for_uart(emulator, uart, re.compile(LOGIN_MARKER), deadline)
                log = before_login + LOGIN_MARKER
                check_markers(log, chip)
            if expect_existing_storage and "formatting storage" in log:
                raise SmokeError("LittleFS formatted storage instead of mounting the existing file system")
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
            if check_display and crash_elf is None:
                # File writes and the battery can take longer than boot on a
                # loaded host.
                shell_deadline = time.monotonic() + SHELL_TIMEOUT
                position = login(emulator, uart, shell_deadline, position, first_login)
                if battery:
                    check_linked_stack(emulator, uart, shell_deadline, position, stack_limit)
                elif not expect_wifi_profile:
                    position = check_hexdump(emulator, uart, shell_deadline, position)
                    check_root_shell(emulator, uart, shell_deadline, position)
            elif native_images:
                # The seeded image boots to the login prompt; the shell checks
                # can take longer than the boot on a loaded host.
                shell_deadline = time.monotonic() + SHELL_TIMEOUT
                check_native_images(emulator, uart, shell_deadline, position)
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
    if crash_elf is not None:
        check_crash_report(flash, crash_elf, log)
    return flash


WIFI_TEST_NAME = b"QEMU smoke fixture"
ESP32_S3_STORAGE_OFFSET = 0x360000
ESP32_S3_STORAGE_LENGTH = 0x0A0000
ESP32_C6_STORAGE_OFFSET = 0x210000
ESP32_C6_STORAGE_LENGTH = 0x1F0000


def check_crash_report(flash, crash_elf, log):
    from littlefs import LittleFS, UserContext

    data = flash.read_bytes()[ESP32_S3_STORAGE_OFFSET:]
    filesystem = LittleFS(
        context=UserContext(buffer=bytearray(data)),
        block_size=4096, block_count=ESP32_S3_STORAGE_LENGTH // 4096,
        read_size=256, prog_size=256, cache_size=256, lookahead_size=16,
        mount=False,
    )
    filesystem.mount()
    with filesystem.open("/system/crashes/1-kernel.xcr", "rb") as stream:
        record = stream.read()
    if len(record) < 256 or record[:4] != b"XCR1":
        raise SmokeError("the imported crash header is missing")
    checksum, version, header_size, size = struct.unpack_from("<IHHI", record, 4)
    if version != 1 or header_size != 256 or size != len(record) or zlib.crc32(record[8:]) != checksum:
        raise SmokeError("the imported crash record failed validation")
    if record[16:19] != bytes([1, 2, 1]):
        raise SmokeError("the report does not describe an ESP32-S3 panic and software reset")
    with crash_elf.open("rb") as stream:
        identifier = hashlib.file_digest(stream, "sha256").digest()
    if record[19] != 1 or record[104:136] != identifier:
        raise SmokeError("the imported crash report does not match the firmware ELF")
    frames = record[219]
    message_size, stack_size, log_size = struct.unpack_from("<HHH", record, 220)
    if 256 + frames * 8 + message_size + stack_size + log_size != size:
        raise SmokeError("the crash payload has an invalid size")
    message = record[256 + frames * 8:256 + frames * 8 + message_size]
    if b"Crash report smoke test" not in message:
        raise SmokeError("the crash message was not retained")
    if frames == 0 or stack_size == 0:
        raise SmokeError("the crash did not capture a backtrace and stack window")
    # The panic message gives the same calls after the address of the panic
    # handler, at most 16 addresses in total (decision 0115).
    calls = struct.unpack_from(f"<{frames}Q", record, 256)
    line = re.search(r"^Backtrace:((?: 0x[0-9a-f]+)+)\r?$", log, re.MULTILINE)
    if line is None:
        raise SmokeError("the panic message has no backtrace")
    addresses = [int(address, 16) for address in line[1].split()]
    if tuple(addresses[1:]) != calls[:15]:
        raise SmokeError("the panic message and the crash report have different calls")
    flash.with_name("1-kernel.xcr").write_bytes(record)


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
    path = "/configuration/system/wifi.json"
    document = {"version": 1, "ssid": WIFI_TEST_NAME.decode(), "authentication": "open", "credential": ""}
    with filesystem.open(path, "wb") as profile:
        profile.write(json.dumps(document).encode())
    # A regular file of root with the mode 0600.
    filesystem.setattr(path, 1, littlefs_attribute(0x100000, 0, 0, 0o600, 1))
    filesystem.unmount()
    data[offset:] = storage.buffer
    destination.write_bytes(data)
    return destination


def littlefs_attribute(inode, owner, group, mode, kind):
    """Core's LittleFS attribute 1: inode, four timestamps, owner, group, mode,
    entry kind and version of the record. Core refuses each other version."""
    version = 1
    return struct.pack("<5Q3H2B", inode, 0, 0, 0, 0, owner, group, mode, kind, version)


def add_native_sdk_images(image, destination, sdk_image, refused_image):
    """Install the smoke account and the two native SDK images into the C6 image.

    The C6 QEMU machine has no entropy source, so the firmware cannot create
    an account at the login prompt (no seed marker is processed, and the salt
    needs the random device), so the account record is seeded instead, with
    the PBKDF2-SHA256 password hash Core's authentication writes. The images
    go into the account's home, executable by its owner.
    """
    from littlefs import LittleFS, UserContext

    data = bytearray(image.read_bytes())
    offset = ESP32_C6_STORAGE_OFFSET
    length = ESP32_C6_STORAGE_LENGTH
    if len(data) != offset + length:
        raise SmokeError("ESP32-C6 emulator flash does not match the test partition layout")
    storage = UserContext(buffer=data[offset:])
    filesystem = LittleFS(
        context=storage, block_size=4096, block_count=length // 4096,
        read_size=256, prog_size=256, cache_size=256, lookahead_size=16,
    )

    def write(path, contents, inode, owner, group, mode):
        with filesystem.open(path, "wb") as file:
            file.write(contents)
        filesystem.setattr(path, 1, littlefs_attribute(inode, owner, group, mode, 1))

    digest = hashlib.pbkdf2_hmac(
        "sha256", FIRST_PASSWORD, C6_SALT.encode(), C6_HASH_ROUNDS, 32
    ).hex()
    user_record = json.dumps({
        "version": 1,
        "identifier": C6_USER_IDENTIFIER,
        "name": C6_ACCOUNT,
        "primary_group": C6_USER_IDENTIFIER,
        "sudo": True,
        "home": f"/users/{C6_ACCOUNT}",
        "hash": f"pbkdf2-sha256${C6_HASH_ROUNDS}${digest}",
        "salt": C6_SALT,
    }).encode()
    write(f"/system/accounts/users/{C6_ACCOUNT}", user_record, 0x100001, 0, 0, 0o600)
    write("/system/accounts/groups/sudo", json.dumps({
        "identifier": C6_SUDO_GROUP_IDENTIFIER, "name": "sudo", "users": [C6_USER_IDENTIFIER],
    }).encode(), 0x100002, 0, 0, 0o600)
    write(f"/system/accounts/groups/{C6_ACCOUNT}", json.dumps({
        "identifier": C6_USER_IDENTIFIER, "name": C6_ACCOUNT,
        "users": [C6_USER_IDENTIFIER], "private": True,
    }).encode(), 0x100003, 0, 0, 0o600)
    home = f"/users/{C6_ACCOUNT}"
    filesystem.mkdir(home)
    filesystem.setattr(
        home, 1, littlefs_attribute(0x100004, C6_USER_IDENTIFIER, C6_USER_IDENTIFIER, 0o755, 2)
    )
    write(C6_NATIVE_EXAMPLE, sdk_image.read_bytes(), 0x100005,
          C6_USER_IDENTIFIER, C6_USER_IDENTIFIER, 0o755)
    write(C6_NATIVE_REFUSED, refused_image.read_bytes(), 0x100006,
          C6_USER_IDENTIFIER, C6_USER_IDENTIFIER, 0o755)
    filesystem.unmount()
    data[offset:] = storage.buffer
    destination.write_bytes(data)
    print(f"Installed the smoke account and the native SDK images into {destination}", flush=True)
    return destination


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--crash-elf", type=Path)
    parser.add_argument("--panic-restart", action="store_true",
                        help="check a firmware that panics once after power on (C3 only)")
    parser.add_argument("--chip", choices=("esp32s3", "esp32c3", "esp32c6"), default="esp32s3")
    parser.add_argument("--sdk-image", type=Path,
                        help="the riscv32imac SDK example image the C6 run loads and runs")
    parser.add_argument("--refused-image", type=Path,
                        help="the SDK image needing an absent extension that the C6 loader refuses")
    parser.add_argument("qemu", type=Path)
    parser.add_argument("image", type=Path)
    parser.add_argument("runs", type=Path)
    args = parser.parse_args()
    if args.chip == "esp32c6" and not (args.sdk_image and args.refused_image):
        parser.error("--chip esp32c6 needs --sdk-image and --refused-image")
    try:
        qemu = str(args.qemu.resolve())
        runs = args.runs.resolve()
        # run() changes the working directory to the run's, so resolve the
        # image paths before it.
        sdk_image = args.sdk_image.resolve() if args.sdk_image else None
        refused_image = args.refused_image.resolve() if args.refused_image else None
        stack_limit = linked_stack_limit() if args.chip == "esp32s3" else 0
        crash_elf = args.crash_elf.resolve() if args.crash_elf is not None else None
        if crash_elf is not None and args.chip != "esp32s3":
            parser.error("--crash-elf requires the esp32s3 board")
        if args.panic_restart and args.chip != "esp32c3":
            parser.error("--panic-restart requires the esp32c3 board")
        flash = run(args.chip, qemu, args.image.resolve(), runs,
                    stack_limit=stack_limit, first_login=True, crash_elf=crash_elf,
                    panic_restart=args.panic_restart)
        directories = {flash.parent}
        if args.chip == "esp32s3" and crash_elf is None:
            # The next runs boot the image of the first run, so it already
            # holds the administrator home: add the battery input files there.
            inject_stack_battery(flash)
            directories.add(
                run(args.chip, qemu, flash, runs, stack_limit=stack_limit, battery=True).parent
            )
            provisioned = add_wifi_profile(flash, flash.with_name("flash-with-wifi-profile.bin"))
            directories.add(run(args.chip, qemu, provisioned, runs, expect_wifi_profile=True).parent)
        elif args.chip == "esp32c3" and not args.panic_restart:
            directories.add(
                run(args.chip, qemu, flash, runs, expect_existing_storage=True).parent
            )
        elif args.chip == "esp32c6":
            # The first run formats the file system but cannot create an
            # account: seed one with the two native SDK images, then boot again.
            provisioned = add_native_sdk_images(
                flash, flash.with_name("flash-with-sdk-images.bin"), sdk_image, refused_image
            )
            directories.add(run(args.chip, qemu, provisioned, runs, native_images=True).parent)
        remove_flash_copies(directories)
    except SmokeError as error:
        print(f"{args.chip} smoke check failed: {error}", file=sys.stderr)
        sys.exit(1)
