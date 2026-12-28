"""Copy the ELF file of a built board release, to find the lines of a panic."""

import argparse
import hashlib
import os
from pathlib import Path
import shutil
import tomllib


# The digest of the ELF file in an application image: the image header (24
# bytes) and the header of the first segment (8 bytes) come before the
# application descriptor, which holds `app_elf_sha256` at offset 144.
ELF_DIGEST = slice(176, 208)


def release_elf(board, output, root):
    """Copy BOARD.elf to `output`.

    espflash puts the digest of the ELF file into an Espressif image, and a
    crash report holds the same digest. Check it: a later build of the board
    can replace the ELF file. The image of the Arduino Nano 33 BLE holds no
    digest, so its ELF file is copied without a check.
    """
    budget = tomllib.loads((root / "tools/ci/size_budgets.toml").read_text())["board"][board]
    cargo_target = os.environ.get("CARGO_TARGET_DIR", "target")
    source = root / budget["elf"].replace("{cargo_target}", cargo_target)
    if source.name == f"{board}.elf":
        with source.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").digest()
        image = root / "target/board-release" / board / f"{board}.bin"
        if image.read_bytes()[ELF_DIGEST] != digest:
            raise ValueError(f"{source} is not the ELF file of {image}")
    output.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, output / f"{board}.elf")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("board", help="board identifier, for example esp32-generic")
    parser.add_argument(
        "--output", type=Path,
        help="output directory (default: the release directory of the board)",
    )
    arguments = parser.parse_args()
    output = arguments.output or Path("target/board-release") / arguments.board
    try:
        release_elf(arguments.board, output, Path.cwd())
    except (OSError, ValueError, KeyError) as error:
        raise SystemExit(str(error)) from error


if __name__ == "__main__":
    main()
