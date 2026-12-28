"""Tests for the copy of the firmware ELF file of a release."""

import hashlib
import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock

from release_elf import release_elf

ELF = b"\x7fELF firmware"


class ReleaseElf(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.write("tools/ci/size_budgets.toml", b"""
[board.esp32-generic]
elf = "target/espressif-emulator/esp32-generic.elf"
[board.nano-33-ble]
elf = "{cargo_target}/release/nano_33_ble_example"
""")

    def write(self, name, data):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)

    def test_copies_the_elf_file_that_the_image_names(self):
        self.write("target/espressif-emulator/esp32-generic.elf", ELF)
        self.write("target/board-release/esp32-generic/esp32-generic.bin",
                   bytes(176) + hashlib.sha256(ELF).digest() + bytes(64))
        release_elf("esp32-generic", self.root / "out", self.root)
        self.assertEqual((self.root / "out/esp32-generic.elf").read_bytes(), ELF)

    def test_refuses_the_elf_file_of_another_build(self):
        self.write("target/espressif-emulator/esp32-generic.elf", ELF + b"changed")
        self.write("target/board-release/esp32-generic/esp32-generic.bin",
                   bytes(176) + hashlib.sha256(ELF).digest() + bytes(64))
        with self.assertRaisesRegex(ValueError, "is not the ELF file of"):
            release_elf("esp32-generic", self.root / "out", self.root)
        self.assertFalse((self.root / "out").exists())

    def test_copies_the_elf_file_of_a_board_without_an_espressif_image(self):
        self.write("target/release/nano_33_ble_example", ELF)
        with mock.patch.dict(os.environ, {"CARGO_TARGET_DIR": "target"}):
            release_elf("nano-33-ble", self.root / "out", self.root)
        self.assertEqual((self.root / "out/nano-33-ble.elf").read_bytes(), ELF)


if __name__ == "__main__":
    unittest.main()
