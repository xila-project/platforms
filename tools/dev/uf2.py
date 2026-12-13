#!/usr/bin/env python3
"""Convert a raw flash image to a UF2 file.

UF2 is the file format that the USB drive of the RP2350 boot ROM accepts:
copy the file to the drive and the ROM writes it to the flash. Each 512-byte
block of the file carries 256 bytes of the image, their flash address and the
family identifier of the chip.

Usage: uf2.py --base 0x10000000 --family rp2350-arm-secure IMAGE OUTPUT
"""
import argparse
from pathlib import Path
import struct

FIRST_MAGIC = 0x0A324655
SECOND_MAGIC = 0x9E5D5157
FINAL_MAGIC = 0x0AB16F30
# The block names a family identifier in the field that otherwise holds the
# file size.
FAMILY_IDENTIFIER_PRESENT = 0x00002000
BLOCK_SIZE = 512
PAYLOAD_SIZE = 256
DATA_SIZE = 476

FAMILIES = {
    # Arm code in Secure mode, as embassy-rp marks its IMAGE_DEF block.
    "rp2350-arm-secure": 0xE48BFF59,
    "rp2350-arm-non-secure": 0xE48BFF5B,
    "rp2350-risc-v": 0xE48BFF5A,
    # Data, not code: for example a file system image.
    "data": 0xE48BFF58,
}


def convert(image: bytes, base: int, family: int) -> bytes:
    """Return the UF2 blocks that write `image` at the flash address `base`.

    The last page is padded with 0xFF, the value of erased flash.
    """
    if base % PAYLOAD_SIZE:
        raise ValueError(f"the base address {base:#x} is not on a 256-byte page")
    if not image:
        raise ValueError("the image is empty")
    pages = [image[offset:offset + PAYLOAD_SIZE] for offset in range(0, len(image), PAYLOAD_SIZE)]
    blocks = bytearray()
    for index, page in enumerate(pages):
        page = page.ljust(PAYLOAD_SIZE, b"\xff")
        header = struct.pack(
            "<8I",
            FIRST_MAGIC,
            SECOND_MAGIC,
            FAMILY_IDENTIFIER_PRESENT,
            base + index * PAYLOAD_SIZE,
            PAYLOAD_SIZE,
            index,
            len(pages),
            family,
        )
        blocks += header + page.ljust(DATA_SIZE, b"\x00") + struct.pack("<I", FINAL_MAGIC)
    return bytes(blocks)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--base", required=True, type=lambda text: int(text, 0),
                        help="flash address of the first byte of the image")
    parser.add_argument("--family", required=True, choices=sorted(FAMILIES))
    parser.add_argument("image", type=Path, help="raw image, as llvm-objcopy -O binary writes it")
    parser.add_argument("output", type=Path)
    arguments = parser.parse_args()
    data = convert(arguments.image.read_bytes(), arguments.base, FAMILIES[arguments.family])
    arguments.output.parent.mkdir(parents=True, exist_ok=True)
    arguments.output.write_bytes(data)
    print(f"{arguments.output}: {len(data) // BLOCK_SIZE} blocks")


if __name__ == "__main__":
    main()
