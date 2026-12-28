#!/usr/bin/env python3
"""Print the identity of a board as shell exports for its firmware build.

The console responder of the firmware reads XILA_BOARD and XILA_FLASH_LAYOUT at
build time and gives them to a host (Core decision 0469). This script is the one
place that makes the two values, from files that each board already has. Each
firmware build evaluates its output:

    identity=$(python3 tools/dev/board_identity.py examples/boards/wt32-sc01)
    eval "$identity"

The layout value is `sha256:` and the digest of the partition table that
nanoflash generates. A firmware update manifest names the layout with the same
digest (decision 0073). A board without such a table has the digest of one line
for each partition: its name, offset and size (decision 0118).
"""

import argparse
import csv
import hashlib
import json
from pathlib import Path
import shlex
import subprocess
import tempfile


def partition_list(partitions):
    return "".join(f"{name} {offset:#x} {size:#x}\n" for name, offset, size in partitions).encode()


def layout_content(directory):
    """Return the bytes that identify the flash layout of the board."""
    layout = directory / "layout.toml"
    if not layout.is_file():
        table = directory / "partitions.csv"
        if not table.is_file():
            raise SystemExit(f"{directory} has no layout.toml and no partitions.csv: give a board directory")
        lines = table.read_text(encoding="utf-8").splitlines()
        rows = csv.reader(line for line in lines if line.strip() and not line.startswith("#"))
        return partition_list((row[0].strip(), int(row[3], 0), int(row[4], 0)) for row in rows)
    partitions = json.loads(subprocess.check_output(
        ["nanoflash", "layout", "check", str(layout), "--json"], text=True,
    ))["report"]["partitions"]
    if all(partition["role"] != "partition-table" for partition in partitions):
        return partition_list((part["name"], part["offset"], part["size"]) for part in partitions)
    with tempfile.TemporaryDirectory() as temporary:
        table = Path(temporary) / "partition-table.bin"
        subprocess.run(
            ["nanoflash", "layout", "write", str(layout), "--format", "espressif",
             "--output", str(table)],
            check=True, stdout=subprocess.DEVNULL,
        )
        return table.read_bytes()


def identity(directory):
    """Return the environment variables of the firmware build."""
    return {
        # The name of the board in the release files.
        "XILA_BOARD": directory.name.replace("_", "-"),
        "XILA_FLASH_LAYOUT": f"sha256:{hashlib.sha256(layout_content(directory)).hexdigest()}",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    parser.add_argument("directory", type=Path, help="the directory of the board crate")
    for name, value in identity(parser.parse_args().directory).items():
        print(f"export {name}={shlex.quote(value)}")


if __name__ == "__main__":
    main()
