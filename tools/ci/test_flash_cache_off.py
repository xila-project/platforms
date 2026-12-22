"""Tests of the check for flash use with the flash cache off (tools/dev/flash_cache_off.py)."""

import importlib.util
import struct
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SPECIFICATION = importlib.util.spec_from_file_location(
    "flash_cache_off", ROOT / "tools" / "dev" / "flash_cache_off.py"
)
flash_cache_off = importlib.util.module_from_spec(SPECIFICATION)
SPECIFICATION.loader.exec_module(flash_cache_off)

FUNCTIONS = [(0x40378424, 0x40378450, "flash_write")]
FORBIDDEN = [
    (".rwtext", 0x40378E00, 0x4037C000),
    (".rodata", 0x3C000120, 0x3C061ED8),
    (".text", 0x42070020, 0x422AD3A9),
]


def check(instruction, literals=None, address=0x40378430):
    # The form of the lines of `xtensa-esp32s3-elf-objdump -d --no-show-raw-insn`.
    line = f"{address:x}:\t{instruction}"
    return flash_cache_off.violations([line], FUNCTIONS, (literals or {}).get, FORBIDDEN)


class Violations(unittest.TestCase):
    def test_reports_the_address_of_a_constant_in_flash(self):
        messages = check(
            "l32r\ta8, 40378400 <_rwtext_start> (3c000200 <.Lswitch.table>)",
            {0x40378400: 0x3C000200},
        )
        self.assertEqual(
            messages, ["0x40378430 flash_write: loads the address 0x3c000200 in .rodata"]
        )

    def test_reports_functions_in_flash_and_in_unchecked_ram_code(self):
        literals = {0x40378400: 0x42070020, 0x40378404: 0x40378E00}
        self.assertIn("in .text", check("l32r\ta8, 40378400 <a>", literals)[0])
        self.assertIn("in .rwtext", check("l32r\ta8, 40378404 <a>", literals)[0])
        self.assertIn("in .text", check("call8\t42070020 <memcpy>")[0])
        self.assertIn("in .rwtext", check("j\t40378e10 <a+0x10>")[0])

    def test_reports_a_literal_that_is_in_flash(self):
        messages = check("l32r\ta8, 42070020 <a>", {0x42070020: 1})
        self.assertEqual(
            messages, ["0x40378430 flash_write: reads its literal from 0x42070020 in .text"]
        )

    def test_accepts_ram_rom_and_the_start_of_the_psram_range(self):
        literals = {0x40378400: 0x3C000000, 0x40378404: 0x3FC96408, 0x40378408: 0x40000BDC}
        for literal in literals:
            self.assertEqual(check(f"l32r\ta8, {literal:x} <a>", literals), [])
        self.assertEqual(check("call8\t40378470 <flash_erase>"), [])
        self.assertEqual(check("callx8\ta8"), [])

    def test_ignores_literal_pools_between_functions(self):
        self.assertEqual(check("call8\t42070020 <a>", address=0x40378400), [])

    def test_refuses_an_instruction_without_an_address(self):
        with self.assertRaises(flash_cache_off.CheckError):
            check("call8\tunknown")
        with self.assertRaises(flash_cache_off.CheckError):
            check("l32r\ta8, 40378400 <a>")


class Alignment(unittest.TestCase):
    # `esp_rom_spiflash_enable_write` of the WT32-SC01: 0x40081278 is a padding byte.
    FUNCTIONS = [(0x4008126F, 0x40081284, "enable_write")]
    SHIFTED = [
        "4008126f:\tl32i.n\ta8, a1, 0",
        "40081271:\tbnone\ta7, a8, 40081279 <enable_write+0xa>",
        "40081274:\tmovi.n\ta2, 0",
        "40081276:\tretw.n",
        "40081278:\tlsi\tf0, a1, 0x224",
        "4008127b:\tbnez.n\ta13, 400812ba <program_page+0x36>",
        "4008127d:\tl32r\ta0, 4007e014 <a>",
        "40081280:\t.byte\t0xff",
        "40081281:\tj\t4008126f <enable_write>",
    ]
    CORRECT = [
        "40081279:\tl32r\ta10, 40080404 <a>",
        "4008127c:\tcallx8\ta10",
        "4008127e:\tmovi.n\ta10, 1",
        "40081281:\tj\t4008126f <enable_write>",
    ]

    def test_decodes_again_from_the_target_after_a_padding_byte(self):
        ranges = []

        def disassemble(start, end):
            ranges.append((start, end))
            return ["", "40081279 <enable_write+0xa>:", *self.CORRECT]

        lines = flash_cache_off.aligned(self.SHIFTED, self.FUNCTIONS, disassemble)
        self.assertEqual(lines, self.SHIFTED[:4] + self.CORRECT)
        self.assertEqual(ranges, [(0x40081279, 0x40081284)])

    def test_keeps_a_disassembly_without_padding(self):
        lines = self.SHIFTED[:1] + self.SHIFTED[2:4]
        self.assertEqual(flash_cache_off.aligned(lines, self.FUNCTIONS, None), lines)


def elf(text_address, sections):
    """Return an ELF with `.text`, the given allocated sections and one function symbol."""
    names = b"\0"
    body = b""
    headers = [struct.pack("<IIIIIIIIII", *[0] * 10)]
    contents = [(".text", 1, 2, text_address, b"\0" * 8, 0)]
    contents += [(name, 1, 2, address, data, 0) for name, address, data in sections]
    symbol = struct.pack("<IIIBBH", 1, 0x40378404, 4, 2, 0, 1)
    contents.append((".symtab", 2, 0, 0, symbol, len(contents) + 2))
    contents.append((".strtab", 3, 0, 0, b"\0serve\0", 0))
    for name, kind, flags, address, data, link in contents:
        headers.append(
            struct.pack("<IIIIIIIIII", len(names), kind, flags, address, 52 + len(body), len(data), link, 0, 4, 0)
        )
        names += name.encode() + b"\0"
        body += data
    headers.append(struct.pack("<IIIIIIIIII", len(names), 3, 0, 0, 52 + len(body), len(names) + 10, 0, 0, 1, 0))
    body += names + b".shstrtab\0"
    header = b"\x7fELF\x01\x01\x01" + b"\0" * 9
    header += struct.pack("<HHIIIIIHHHHHH", 2, 94, 1, 0, 0, 52 + len(body), 0, 52, 0, 0, 40, len(headers), len(headers) - 1)
    return header + body + b"".join(headers)


class ElfReader(unittest.TestCase):
    def load(self, data):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "firmware.elf"
            path.write_bytes(data)
            return flash_cache_off.Elf(path)

    def test_reads_sections_functions_and_literals(self):
        image = self.load(
            elf(
                0x42070020,
                [
                    (".rwtext.checked", 0x40378400, struct.pack("<II", 0x3C000120, 0)),
                    (".rwtext", 0x40378E00, b"\0" * 4),
                    (".rodata", 0x3C000120, b"\0" * 4),
                    (".data", 0x3FC93828, b"\0" * 4),
                ],
            )
        )
        self.assertEqual(image.range(".rwtext.checked"), (0x40378400, 0x40378408))
        self.assertEqual(image.read_word(0x40378400), 0x3C000120)
        self.assertIsNone(image.read_word(0x50000000))
        self.assertEqual(
            image.functions(0x40378400, 0x40378408), [(0x40378404, 0x40378408, "serve")]
        )
        self.assertEqual([name for name, _, _ in image.forbidden()], [".text", ".rwtext", ".rodata"])

    def test_instruction_ram_of_the_esp32_s3_is_not_flash_of_the_esp32(self):
        self.assertEqual(
            self.load(elf(0x400D0020, [(".rodata", 0x3F400120, b"\0" * 4)])).flash_windows(),
            flash_cache_off.FLASH_WINDOWS["ESP32"],
        )
        with self.assertRaises(flash_cache_off.CheckError):
            self.load(elf(0x08000000, [])).flash_windows()


if __name__ == "__main__":
    unittest.main()
