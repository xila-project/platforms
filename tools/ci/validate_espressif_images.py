"""Validate ESP-IDF image checksums and appended digests."""
from hashlib import sha256
from pathlib import Path
import sys


HEADER_SIZE = 24
SEGMENT_HEADER_SIZE = 8
CHECKSUM_INITIAL = 0xEF
IMAGE_MAGIC = 0xE9
DIGEST_SIZE = 32


def validate_image(path: Path) -> int:
    data = path.read_bytes()
    if len(data) < HEADER_SIZE:
        raise ValueError(f"{path}: image is shorter than its header")
    if data[0] != IMAGE_MAGIC or not 1 <= data[1] <= 16:
        raise ValueError(f"{path}: invalid image header")
    if data[HEADER_SIZE - 1] != 1:
        raise ValueError(f"{path}: image header does not declare an appended digest")

    offset = HEADER_SIZE
    checksum = CHECKSUM_INITIAL
    for index in range(data[1]):
        if offset + SEGMENT_HEADER_SIZE > len(data):
            raise ValueError(f"{path}: segment {index} header is truncated")
        length = int.from_bytes(data[offset + 4:offset + 8], "little")
        segment_start = offset + SEGMENT_HEADER_SIZE
        segment_end = segment_start + length
        if segment_end > len(data):
            raise ValueError(f"{path}: segment {index} is truncated")
        for byte in data[segment_start:segment_end]:
            checksum ^= byte
        offset = segment_end

    padding = 15 - (offset % 16)
    checksum_offset = offset + padding
    digest_offset = checksum_offset + 1
    image_end = digest_offset + DIGEST_SIZE
    if image_end > len(data):
        raise ValueError(f"{path}: checksum or digest is truncated")
    if data[checksum_offset] != checksum:
        raise ValueError(
            f"{path}: checksum is 0x{data[checksum_offset]:02x}, expected 0x{checksum:02x}"
        )
    expected_digest = sha256(data[:digest_offset]).digest()
    if data[digest_offset:image_end] != expected_digest:
        raise ValueError(f"{path}: appended SHA-256 digest does not match")
    if image_end != len(data):
        raise ValueError(f"{path}: trailing data follows the appended digest")
    return image_end


def main(arguments: list[str]) -> int:
    if not arguments:
        raise ValueError("provide at least one ESP image path")
    for argument in arguments:
        path = Path(argument)
        size = validate_image(path)
        print(f"{path}: valid ESP image ({size} bytes)")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv[1:]))
    except ValueError as error:
        print(error, file=sys.stderr)
        raise SystemExit(1)
