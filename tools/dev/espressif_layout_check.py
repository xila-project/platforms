#!/usr/bin/env python3
"""Stop a flash that keeps storage when the board has another partition table.

A flash task that keeps the storage partition is safe only when the storage
partition of the board has the same table entry as in the layout. With another
offset, the new storage partition has no LittleFS superblock, and the firmware
formats it at the next boot: all accounts and files are lost. With another
size, the file system does not mount.

The tool reads the partition table from the board with espflash and compares
it with the table that nanoflash generates from the layout:

    python3 tools/dev/espressif_layout_check.py --espflash PATH --chip esp32s3 \\
        --port /dev/ttyACM0 --layout examples/boards/wt32-sc01-plus/layout.toml \\
        --previous-storage 0x410000:0xBF0000

The tool continues when the tables are equal, when only other partitions
differ, or when the board has no table.
When the flash at the table offset of the layout is erased, the tool also
reads the default ESP-IDF table offset (0x8000): a table there is another
layout. Otherwise it prints the backup command and stops, unless the
environment variable XILA_ACCEPT_LAYOUT_CHANGE is 1.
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
# Default offset of the ESP-IDF partition table (CONFIG_PARTITION_TABLE_OFFSET).
DEFAULT_TABLE_OFFSET = 0x8000
# First bytes of an ESP-IDF partition table entry (ESP_PARTITION_MAGIC).
ENTRY_MAGIC = b"\xaa\x50"
ENTRY_LENGTH = 32
STORAGE_LABEL = b"storage"
ACCEPT_VARIABLE = "XILA_ACCEPT_LAYOUT_CHANGE"

SAME = "same"
STORAGE_KEPT = "storage kept"
BLANK = "blank"
DIFFERENT = "different"


def check_length(data, offset):
    """Refuse a read that is not one full table: it proves nothing."""
    if len(data) != TABLE_LENGTH:
        raise ValueError(
            f"read {len(data)} bytes at {offset:#x} instead of {TABLE_LENGTH:#x}",
        )
    return data


def storage_entry(table):
    """The table entry of the storage partition, or None.

    The entry holds the type, the offset, the size, the label and the flags.
    """
    for start in range(0, len(table), ENTRY_LENGTH):
        entry = table[start:start + ENTRY_LENGTH]
        if not entry.startswith(ENTRY_MAGIC):
            return None
        if entry[12:28].rstrip(b"\0") == STORAGE_LABEL:
            return entry
    return None


def compare(read, offset, expected_table):
    """Compare the board with the generated table.

    `read(offset)` returns the TABLE_LENGTH bytes of the board at `offset`.
    The result is the state and the offset of the table that it describes.
    """
    expected = expected_table.ljust(TABLE_LENGTH, b"\xff")[:TABLE_LENGTH]
    board = check_length(read(offset), offset)
    if board == expected:
        return SAME, offset
    if board != b"\xff" * TABLE_LENGTH:
        storage = storage_entry(expected)
        if storage is not None and storage_entry(board) == storage:
            return STORAGE_KEPT, offset
        return DIFFERENT, offset
    if offset != DEFAULT_TABLE_OFFSET:
        other = check_length(read(DEFAULT_TABLE_OFFSET), DEFAULT_TABLE_OFFSET)
        if other.startswith(ENTRY_MAGIC):
            return DIFFERENT, DEFAULT_TABLE_OFFSET
    return BLANK, offset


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
    path = directory / f"board-{offset:x}.bin"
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
        "This task keeps the storage partition, but the table of the board does not",
        "have the storage partition of the new layout. If the storage is at another",
        "offset, the firmware cannot use the files of the board: all accounts and",
        "files are lost, and a full installation is necessary.",
        "If a write of the new table stopped before its end, the files are still in",
        "their place, and the command below keeps them.",
        "The board stays in download mode.",
    ]
    if arguments.previous_storage:
        storage_offset, storage_size = arguments.previous_storage
        lines += [
            "",
            "To keep a copy of the storage of the previous layout, read it first:",
            "  mise run run:espflash -- read-flash --after no-reset \\",
            f"    --chip {arguments.chip} --port \"$FLASH_PORT\" \\",
            f"    {storage_offset:#x} {storage_size:#x} storage-backup.bin",
        ]
    lines += [
        "",
        "Then install the new layout. The firmware formats a storage partition that",
        "holds no file system:",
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
        state, offset = compare(
            lambda address: board_table(arguments, address, directory),
            offset,
            generated_table(arguments.layout, directory),
        )
    if state == SAME:
        print("The board has the partition table of the layout: the storage is kept.")
        return 0
    if state == STORAGE_KEPT:
        print("The board has another partition table with the same storage partition: "
              "the task replaces the table, and the storage is kept.")
        return 0
    if state == BLANK:
        print("The board has no partition table: the task writes it. Files that are still in "
              "the storage partition stay, because the firmware formats only blank storage.")
        return 0
    if os.environ.get(ACCEPT_VARIABLE) == "1":
        print(
            f"The board has another partition table. {ACCEPT_VARIABLE}=1: the task "
            "continues. At the next boot, the firmware formats a storage partition that "
            "holds no file system.",
        )
        return 0
    print(refusal(arguments, offset), file=sys.stderr)
    return 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
