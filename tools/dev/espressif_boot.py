"""Check the boot chain of a board flash image in QEMU.

    espressif_boot.py [--last-line LINE] QEMU MACHINE LAYOUT FLASH_IMAGE RUNS_DIRECTORY

FLASH_IMAGE is the merged flash image of the board: the bootloader, the
partition table and the firmware. The bootloader must read the partition table
and load the firmware at the offset of LAYOUT. The firmware must then print
LINE, by default the line after the mount of the storage partition. The test
stops there: the emulator has no radio.

The ESP32 of QEMU has revision 0.0 without a file of eFuses, and the firmware
needs revision 1.0. The test gives QEMU a file with the bits of revision 3.0.
"""

import argparse
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import tomllib

BOOT_TIMEOUT = 120
MOUNTED = "Xila: LittleFS mounted"
# The eFuse registers of an emulated ESP32 of revision 3.0, as in ESP-IDF
# (tools/idf_py_actions/qemu_ext.py): CHIP_VER_REV1 is bit 15 of word 3 of block
# 0, and CHIP_VER_REV2 is bit 20 of word 5.
ESP32_EFUSES = bytearray(124)
ESP32_EFUSES[13] = 0x80
ESP32_EFUSES[22] = 0x10


def firmware_offset(layout):
    partitions = tomllib.loads(layout.read_text())["partition"]
    return next(entry["offset"] for entry in partitions if entry["role"] == "firmware")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("qemu")
    parser.add_argument("machine")
    parser.add_argument("layout", type=Path)
    parser.add_argument("image", type=Path)
    parser.add_argument("runs", type=Path)
    parser.add_argument("--last-line", default=MOUNTED)
    arguments = parser.parse_args()

    loaded = f"Loaded app from partition at offset {firmware_offset(arguments.layout):#x}"
    arguments.runs.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix=f"boot.{arguments.machine}.", dir=arguments.runs))
    log = directory / "uart.log"
    # QEMU writes to the flash image, so boot a copy.
    flash = directory / "flash.bin"
    flash.write_bytes(arguments.image.read_bytes())
    command = [
        arguments.qemu, "-M", arguments.machine, "-display", "none", "-monitor", "none",
        "-nic", "none", "-serial", f"file:{log}", "-no-reboot",
        "-drive", f"file={flash},if=mtd,format=raw",
    ]
    if arguments.machine == "esp32":
        efuses = directory / "efuses.bin"
        efuses.write_bytes(ESP32_EFUSES)
        command += [
            "-drive", f"file={efuses},if=none,format=raw,id=efuse",
            "-global", "driver=nvram.esp32.efuse,property=drive,value=efuse",
        ]
    with (directory / "qemu.log").open("wb") as diagnostics:
        emulator = subprocess.Popen(command, stdout=diagnostics, stderr=diagnostics)
        try:
            deadline = time.monotonic() + BOOT_TIMEOUT
            while time.monotonic() < deadline and emulator.poll() is None:
                if log.exists() and arguments.last_line in log.read_text(errors="replace"):
                    break
                time.sleep(0.2)
        finally:
            emulator.kill()
            emulator.wait()
    text = log.read_text(errors="replace") if log.exists() else ""
    for marker in (loaded, arguments.last_line):
        if marker not in text:
            print(text[-4000:], file=sys.stderr)
            raise SystemExit(f"{log}: no line {marker!r}")
        print(f"Passed: {marker}", flush=True)


if __name__ == "__main__":
    main()
