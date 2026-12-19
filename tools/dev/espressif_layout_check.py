#!/usr/bin/env python3
"""Stop a flash that keeps storage when the board has another partition table.

A flash task that keeps the storage partition is safe only when the board
already uses the partition table of the layout. With another table, the new
storage partition is at another offset: it has no LittleFS superblock, and the
firmware formats it at the next boot. All accounts and files are lost.

The tool reads the partition table from the board with espflash and compares
it with the table that nanoflash generates from the layout:

    python3 tools/dev/espressif_layout_check.py --espflash PATH --chip esp32s3 \\
        --port /dev/ttyACM0 --layout examples/boards/wt32-sc01-plus/layout.toml \\
        --previous-storage 0x410000:0xBF0000

The tool continues when the tables are equal or when the board has no table.
Otherwise it prints the backup command and stops, unless the environment
variable XILA_ACCEPT_LAYOUT_CHANGE is 1.
"""

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

# ESP-IDF partition tables are at most 0xC00 bytes (CONFIG_PARTITION_TABLE_SIZE).
TABLE_LENGTH = 0xC00
ACCEPT_VARIABLE = "XILA_ACCEPT_LAYOUT_CHANGE"

SAME = "same"
BLANK = "blank"
DIFFERENT = "different"


def compare(board_table, expected_table):
    """Compare the table read from the board with the generated table."""
    expected = expected_table.ljust(TABLE_LENGTH, b"\xff")[:TABLE_LENGTH]
    board = board_table[:TABLE_LENGTH]
    if board == expected:
        return SAME
    if board == b"\xff" * len(board):
        return BLANK
    return DIFFERENT


def parse_region(text):
    """Parse OFFSET:SIZE, both in hexadecimal or decimal."""
    offset, separator, size = text.partition(":")
    if not separator:
        raise argparse.ArgumentTypeError("expected OFFSET:SIZE")
    return int(offset, 0), int(size, 0)


def table_offset(layout):
    """The offset of the partition table of the layout."""
    report = json.loads(subprocess.check_output(
        ["nanoflash", "layout", "check", str(layout), "--json"], text=True,
    ))["report"]
    for partition in report["partitions"]:
        if partition["role"] == "partition-table":
            return partition["offset"]
    raise ValueError(f"{layout}: no partition table")


def generated_table(layout, directory):
    path = directory / "expected.bin"
    subprocess.run(
        ["nanoflash", "layout", "write", "--format", "espressif",
         "--output", str(path), str(layout)],
        check=True, stdout=subprocess.DEVNULL,
    )
    return path.read_bytes()


def board_table(arguments, offset, directory):
    path = directory / "board.bin"
    subprocess.run(
        # Leave the chip in download mode for the flash tool that follows: a
        # board whose firmware uses the USB port for another class cannot
        # enter it again without the BOOT button.
        [arguments.espflash, "read-flash", "--non-interactive", "--after", "no-reset",
         "--chip", arguments.chip, "--port", arguments.port,
         hex(offset), hex(TABLE_LENGTH), str(path)],
        check=True,
    )
    return path.read_bytes()


def refusal(arguments, offset):
    lines = [
        f"The partition table at {offset:#x} on the board differs from {arguments.layout}.",
        "This task keeps the storage partition, but the storage partition of the",
        "new layout is at another offset. The firmware formats it at the next",
        "boot: all accounts and files are lost. A firmware update cannot keep them.",
        "A full installation is necessary. The board stays in download mode.",
    ]
    if arguments.previous_storage:
        storage_offset, storage_size = arguments.previous_storage
        lines += [
            "",
            "To keep a copy of the storage of the previous layout, read it first:",
            f"  mise run run:espflash -- read-flash --chip {arguments.chip} --port \"$FLASH_PORT\" \\",
            f"    {storage_offset:#x} {storage_size:#x} storage-backup.bin",
        ]
    lines += [
        "",
        "Then install the new layout, which formats the storage partition:",
        f"  {ACCEPT_VARIABLE}=1 mise run <the same flash task>",
        "or write the seeded storage image with the erase-storage flash task.",
    ]
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--espflash", required=True, help="the espflash binary")
    parser.add_argument("--chip", required=True, help="the espflash chip name")
    parser.add_argument("--port", required=True, help="the serial port")
    parser.add_argument("--layout", required=True, type=Path, help="the nanoflash layout")
    parser.add_argument(
        "--previous-storage", type=parse_region,
        help="OFFSET:SIZE of the storage partition of the previous layout",
    )
    arguments = parser.parse_args()

    offset = table_offset(arguments.layout)
    with tempfile.TemporaryDirectory() as temporary:
        directory = Path(temporary)
        state = compare(
            board_table(arguments, offset, directory),
            generated_table(arguments.layout, directory),
        )
    if state == SAME:
        print("The board has the partition table of the layout: the storage is kept.")
        return 0
    if state == BLANK:
        print("The board has no partition table: the firmware formats the storage partition.")
        return 0
    if os.environ.get(ACCEPT_VARIABLE) == "1":
        print(
            f"The board has another partition table. {ACCEPT_VARIABLE}=1: the task "
            "continues, and the firmware formats the storage partition at the next boot.",
        )
        return 0
    print(refusal(arguments, offset), file=sys.stderr)
    return 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
