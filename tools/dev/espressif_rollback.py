"""Check the trial boot and the rollback of a two-slot Espressif layout in QEMU.

    espressif_rollback.py QEMU FLASH_IMAGE LAYOUT_REPORT RUNS_DIRECTORY

FLASH_IMAGE is the merged flash image of the board: the bootloader, the
partition table and the firmware in the first update slot. LAYOUT_REPORT is
the output of `nanoflash layout check LAYOUT --json`.

The script copies the firmware into the second slot and writes the ESP-IDF
`otadata` partition, as an over-the-air update does after its checks. Each
case then boots the image in Espressif's QEMU, reads the slot that the
bootloader starts and the state that it writes, and turns the machine off. A
power cycle without a confirmation is the reset of a failed trial boot.

| Case | otadata before | Boot 1 | Boot 2 |
| --- | --- | --- | --- |
| Rollback | slot 1 `New` | slot 1, `PendingVerify` | slot 0, slot 1 `Aborted` |
| Confirmed | slot 1 `Valid` | slot 1 | slot 1 |
| Erased | empty | slot 0, otadata 0 `Valid` with sequence 1 | slot 0 |

After a host installation, which erases `otadata`, the bootloader itself
selects slot 0 with sequence 1, so an update always starts from a selected slot.
The WT32-SC01 Plus console uses the USB Serial/JTAG controller, so the UART log
of QEMU shows the bootloader output only.

Each boot must also switch the flash chip to quad I/O. The test does not run
the Xila update backend: it checks the bootloader, the
partition table and the layout that the backend depends on (decision 0073).
"""

import argparse
import binascii
import json
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import time

BOOT_TIMEOUT = 60
# Time for the application to start after the bootloader loaded it.
APPLICATION_TIME = 3
LOADED = "Loaded app from partition at offset 0x"
# The bootloader switches the flash chip to quad I/O before it loads the
# application (`CONFIG_ESPTOOLPY_FLASHMODE_QIO`). Without the switch, the
# firmware runs from flash in dual I/O.
QUAD_IO = "qio_mode: Enabling"
SECTOR = 0x1000
UNSET = 0xFFFFFFFF
# esp_ota_img_states_t of ESP-IDF.
NEW, PENDING_VERIFY, VALID, ABORTED = 0, 1, 2, 4
STATE_NAMES = {NEW: "New", PENDING_VERIFY: "PendingVerify", VALID: "Valid", 3: "Invalid",
               ABORTED: "Aborted", UNSET: "Undefined"}


def partitions(report):
    entries = json.loads(Path(report).read_text())["report"]["partitions"]
    update_state = next(entry for entry in entries if entry["name"] == "update-state")
    # nanoflash reports an update slot as {"update": {"slot": N}}.
    slots = sorted((entry for entry in entries if isinstance(entry["role"], dict)
                    and "update" in entry["role"]),
                   key=lambda entry: entry["role"]["update"]["slot"])
    if len(slots) != 2:
        raise SystemExit("The layout needs exactly two update slots.")
    return update_state, slots


def entry(sequence, state):
    """One `esp_ota_select_entry_t`: sequence, label, state and CRC-32 of the sequence."""
    crc = binascii.crc32(struct.pack("<I", sequence), UNSET) & UNSET
    return struct.pack("<I20sII", sequence, b"\xff" * 20, state, crc)


def write_update_state(flash, update_state, entries):
    with flash.open("r+b") as stream:
        for index in range(2):
            stream.seek(update_state["offset"] + index * SECTOR)
            stream.write(b"\xff" * SECTOR)
        for index, value in enumerate(entries):
            if value is not None:
                stream.seek(update_state["offset"] + index * SECTOR)
                stream.write(entry(*value))


def read_states(flash, update_state):
    with flash.open("rb") as stream:
        states = []
        for index in range(2):
            stream.seek(update_state["offset"] + index * SECTOR)
            sequence, _, state, _ = struct.unpack("<I20sII", stream.read(32))
            states.append((sequence, state))
    return states


def boot(qemu, flash, log):
    """Boot until the application runs, then turn the machine off. Return the slot offset."""
    command = [
        qemu, "-M", "esp32s3", "-display", "none", "-monitor", "none", "-nic", "none",
        "-serial", f"file:{log}", "-no-reboot",
        "-drive", f"file={flash},if=mtd,format=raw",
    ]
    with (log.parent / f"{log.stem}-qemu.log").open("wb") as diagnostics:
        emulator = subprocess.Popen(command, stdout=diagnostics, stderr=diagnostics)
        try:
            deadline = time.monotonic() + BOOT_TIMEOUT
            while time.monotonic() < deadline and emulator.poll() is None:
                text = log.read_text(errors="replace") if log.exists() else ""
                if LOADED in text:
                    time.sleep(APPLICATION_TIME)
                    break
                time.sleep(0.2)
        finally:
            emulator.terminate()
            try:
                emulator.wait(timeout=10)
            except subprocess.TimeoutExpired:
                emulator.kill()
                emulator.wait()
    text = log.read_text(errors="replace")
    position = text.rfind(LOADED)
    if position < 0:
        print(text[-4000:], file=sys.stderr)
        raise SystemExit(f"{log}: the bootloader did not load an application")
    if QUAD_IO not in text:
        raise SystemExit(f"{log}: the bootloader did not switch the flash to quad I/O")
    return int(text[position + len(LOADED):].split()[0], 16)


def check(condition, message):
    if not condition:
        raise SystemExit(f"Failed: {message}")
    print(f"Passed: {message}", flush=True)


def describe(states):
    return ", ".join(f"sequence {sequence:#x} {STATE_NAMES.get(state, hex(state))}"
                     for sequence, state in states)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("qemu")
    parser.add_argument("image", type=Path)
    parser.add_argument("layout_report", type=Path)
    parser.add_argument("runs", type=Path)
    arguments = parser.parse_args()

    update_state, (slot_a, slot_b) = partitions(arguments.layout_report)
    arguments.runs.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix="rollback.", dir=arguments.runs))
    print(f"Emulator artifacts: {directory}", flush=True)

    base = directory / "base.bin"
    shutil.copyfile(arguments.image, base)
    with base.open("r+b") as stream:
        stream.seek(0, 2)
        if stream.tell() > 16 * 1024 * 1024:
            raise SystemExit("The flash image is larger than 16 MiB.")
        stream.truncate(16 * 1024 * 1024)
        stream.seek(slot_a["offset"])
        firmware = stream.read(slot_a["size"])
        stream.seek(slot_b["offset"])
        stream.write(firmware)

    # Slot 0 was confirmed (sequence 1). The update selects slot 1 (sequence 2).
    cases = [
        ("rollback", [(1, VALID), (2, NEW)],
         [(slot_b, "the new slot starts once", lambda states: states[1][1] == PENDING_VERIFY),
          (slot_a, "a reset without confirmation starts the previous slot",
           lambda states: states[1][1] == ABORTED)]),
        ("confirmed", [(1, VALID), (2, VALID)],
         [(slot_b, "a confirmed slot starts", lambda states: states[1][1] == VALID),
          (slot_b, "a confirmed slot starts again", lambda states: states[1][1] == VALID)]),
        ("erased", [None, None],
         [(slot_a, "erased otadata starts the first slot and selects it",
           lambda states: states[0] == (1, VALID)),
          (slot_a, "erased otadata starts the first slot again",
           lambda states: states[0] == (1, VALID))]),
    ]
    for name, initial, boots in cases:
        flash = directory / f"{name}.bin"
        shutil.copyfile(base, flash)
        write_update_state(flash, update_state, initial)
        for number, (slot, message, state_check) in enumerate(boots, start=1):
            offset = boot(arguments.qemu, flash, directory / f"{name}-{number}.log")
            states = read_states(flash, update_state)
            check(offset == slot["offset"] and state_check(states),
                  f"{name}, boot {number}: {message} "
                  f"(offset {offset:#x}, otadata: {describe(states)})")


if __name__ == "__main__":
    main()
