"""Check the UF2 converter of the Raspberry Pi boards."""
from pathlib import Path
import struct
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools" / "dev"))

from uf2 import BLOCK_SIZE, FAMILIES, FINAL_MAGIC, FIRST_MAGIC, SECOND_MAGIC, convert


class ConvertTests(unittest.TestCase):
    def test_each_page_becomes_one_block_with_its_address(self):
        image = bytes(range(256)) * 2 + b"\x01\x02\x03"
        data = convert(image, 0x1000_0000, FAMILIES["rp2350-arm-secure"])
        self.assertEqual(len(data), 3 * BLOCK_SIZE)
        for index in range(3):
            block = data[index * BLOCK_SIZE:(index + 1) * BLOCK_SIZE]
            first, second, flags, address, size, number, count, family = struct.unpack_from("<8I", block)
            self.assertEqual((first, second), (FIRST_MAGIC, SECOND_MAGIC))
            self.assertEqual(flags, 0x2000)
            self.assertEqual(address, 0x1000_0000 + index * 256)
            self.assertEqual((size, number, count), (256, index, 3))
            self.assertEqual(family, 0xE48BFF59)
            self.assertEqual(struct.unpack_from("<I", block, 508)[0], FINAL_MAGIC)
        last = data[2 * BLOCK_SIZE + 32:2 * BLOCK_SIZE + 32 + 256]
        self.assertEqual(last, b"\x01\x02\x03" + b"\xff" * 253)

    def test_payload_is_the_image(self):
        image = bytes(index % 251 for index in range(1000))
        data = convert(image, 0x1020_0000, FAMILIES["data"])
        payload = b"".join(data[offset + 32:offset + 32 + 256] for offset in range(0, len(data), BLOCK_SIZE))
        self.assertEqual(payload[:len(image)], image)

    def test_refuses_an_unaligned_base_and_an_empty_image(self):
        with self.assertRaises(ValueError):
            convert(b"\x00", 0x1000_0080, FAMILIES["data"])
        with self.assertRaises(ValueError):
            convert(b"", 0x1000_0000, FAMILIES["data"])


if __name__ == "__main__":
    unittest.main()
