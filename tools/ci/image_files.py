"""Fail when the image of a board has lost a device or a program.

`image_files.py BOARD` reads the symbols of the linked firmware ELF that the board
build wrote. `size_budgets.toml` gives the path of this file. The linker keeps the
functions of a device or a program only if the firmware mounts it, so the types of the
functions show what the firmware has. `image_files.toml` lists the types that each board
must have.

A type that is not in the list does not fail the check: the script prints it.
"""

import argparse
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib

from size_report import firmware_elf, load_budgets

EXPECTED = Path(__file__).with_name("image_files.toml")
METHOD = re.compile(
    r"<(?!dyn )(.+) as (?:file_system::operations::\S+|executable::traits::ExecutableTrait)>::\w+"
)
WRAPPER = re.compile(r"^(?:executable::ExecutableWrapper|drivers_peripherals::PeripheralDevice)<")


def file_types(symbol_table):
    """Return the types of devices and programs in the output of `nm --demangle`.

    A type has the name of its crate, no other path and no generic argument. The type in
    `ExecutableWrapper` or `PeripheralDevice` takes the place of this wrapper.
    """
    types = set()
    for line in symbol_table.splitlines():
        if match := METHOD.fullmatch(line.split(" ", 2)[2]):
            name = re.sub(r"::(?:\w+::)+", "::", match[1])
            types.add(WRAPPER.sub("", name).split("<")[0].rstrip(">"))
    return types


def load_expected(path=EXPECTED):
    """Return the expected types of each board."""
    boards = {}
    for group in tomllib.loads(path.read_text(encoding="utf-8"))["group"]:
        for board in group["boards"]:
            boards.setdefault(board, set()).update(group["types"])
    return boards


def main(arguments=None):
    expected = load_expected()
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("board", choices=expected)
    parser.add_argument("--elf", type=Path, help="another linked image, with its symbols")
    options = parser.parse_args(arguments)
    board = load_budgets()[options.board]
    elf = options.elf or firmware_elf(board, os.environ.get("CARGO_TARGET_DIR", "target"))
    found = file_types(subprocess.run(
        ["nm", "--demangle", "--defined-only", str(elf)], capture_output=True, text=True, check=True,
    ).stdout)
    missing = sorted(expected[options.board] - found)
    print("Not in image_files.toml:", ", ".join(sorted(found - expected[options.board])))
    for name in missing:
        print(f"Error: the image of {options.board} has no {name}", file=sys.stderr)
    print(f"{len(expected[options.board]) - len(missing)} of {len(expected[options.board])} devices and programs")
    return int(bool(missing))


if __name__ == "__main__":
    sys.exit(main())
