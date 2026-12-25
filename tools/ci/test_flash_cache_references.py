"""Tests of the check of the code that runs with the flash cache off.

`tools/dev/flash_cache` holds one good and one bad case for the ESP32. An
installed Xtensa toolchain assembles, links and disassembles them. Without a
toolchain, as in the continuous integration, the tests read the stored `objdump`
output of the same ELF files. After a change of a case, write its output again:

    xtensa-esp32-elf-as -o CASE.o CASE.S
    xtensa-esp32-elf-ld -T link.ld -o CASE.elf CASE.o
    xtensa-esp32-elf-objdump -h -t --demangle CASE.elf > CASE.objdump
    xtensa-esp32-elf-objdump -d --no-show-raw-insn CASE.elf >> CASE.objdump
"""

import contextlib
import io
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

import flash_cache_references
from flash_cache_references import ALLOW_KEYS, ALLOW_LIST, FLASH, Firmware
from stack_frames import StackError, load_allow_list
from test_espressif_atomics import xtensa_tools

ROOT = Path(__file__).resolve().parents[2]
CASES = ROOT / "tools" / "dev" / "flash_cache"
SCRIPT = ROOT / "tools" / "dev" / "build_espressif_image.sh"


def load(case):
    """Return the firmware of a case."""
    tools = xtensa_tools()
    if tools is None:
        return Firmware((CASES / f"{case}.objdump").read_text(encoding="utf-8").splitlines())
    assembler, linker, objdump = tools
    with tempfile.TemporaryDirectory() as directory:
        unlinked, elf = Path(directory) / f"{case}.o", Path(directory) / f"{case}.elf"
        subprocess.run([assembler, "-o", unlinked, CASES / f"{case}.S"], check=True)
        # GNU ld accepts the bad case, although `link.ld` has the rules of esp-hal.
        subprocess.run([linker, "-T", CASES / "link.ld", "-o", elf, unlinked], check=True)
        return flash_cache_references.read_firmware(objdump, elf)


def check(firmware, allowed=()):
    """Return the report of the check as one text, and its result."""
    lines, failed = flash_cache_references.check(firmware, "esp32", list(allowed))
    return "\n".join(lines), failed


def pool(*instructions):
    """Return a firmware where `instructions` follow the function `reader`."""
    return Firmware([
        "  0 .rodata       00000010  3f400020  3f400020  00001000  2**2",
        "  1 .rwtext.checked 00000100  40080400  40080400  00001400  2**2",
        "3f400020 l     O .rodata\t00000010 switch_table",
        "40080404 l     F .rwtext.checked\t00000006 reader",
        "40080404 <reader>:",
        "40080404:\tl32r\ta8, 40080400 <reader-0x4> (3ffb0000 <state>)",
        "40080407:\tl32r\ta8, 40080410 <reader+0xc> (3ffb0004 <state+0x4>)",
        *instructions,
    ])


class Cases(unittest.TestCase):
    def test_references_to_ram_and_rom_pass(self):
        text, failed = check(load("ram_references"))
        self.assertFalse(failed, text)
        self.assertEqual(
            text, "Flash cache: checked 2 functions of .rwtext.checked "
            "and 1 other function(s) that use the cache or the flash")

    def test_a_flash_constant_and_unchecked_code_fail_with_their_names(self):
        text, failed = check(load("flash_references"))
        self.assertTrue(failed)
        self.assertRegex(
            text, r"ERROR: erase_sector at 0x\w+ loads 0x3f400024, switch_table\+0x4 in \.rodata\n")
        self.assertRegex(
            text, r"ERROR: erase_sector at 0x\w+ calls 0x\w+, unchecked_helper in \.rwtext\n")
        self.assertIn("Error: 4 wrong reference(s)", text)

    def test_other_code_fails_when_it_reads_flash_with_a_cache_off_or_erases_flash(self):
        text, failed = check(load("flash_references"))
        self.assertTrue(failed)
        self.assertRegex(
            text, r"ERROR: map_memory\+0x\w+ in \.rwtext, with a cache off, at 0x\w+ "
            r"loads 0x3f400020, switch_table in \.rodata\n")
        self.assertRegex(
            text, r"ERROR: erase_from_other_code\+0x\w+ in \.rwtext at 0x\w+ "
            r"uses 0x400009fc, esp_rom_spiflash_erase_sector\n")

    def test_an_allow_list_entry_permits_only_its_symbol(self):
        entry = {"function": "erase_sector", "symbol": "switch_table", "issue": "an issue"}
        text, failed = check(load("flash_references"), [entry])
        self.assertTrue(failed)
        self.assertIn("allowed: erase_sector", text)
        self.assertIn("(an issue)", text)
        self.assertIn("Error: 3 wrong reference(s)", text)

    def test_an_unused_entry_prints_a_note(self):
        entry = {"function": "erase_sector", "symbol": "switch_table", "issue": "an issue"}
        text, failed = check(load("ram_references"), [entry])
        self.assertFalse(failed)
        self.assertIn("Note: no reference matches `erase_sector` and `switch_table`", text)


class Disassembly(unittest.TestCase):
    FLASH_LOAD = "l32r\ta2, 40080400 <reader-0x4> (3f400020 <switch_table>)"

    def test_a_constant_that_decodes_as_a_load_is_no_reference(self):
        text, failed = check(pool(f"40080410:\t{self.FLASH_LOAD}"))
        self.assertFalse(failed, text)

    def test_code_without_a_symbol_is_read(self):
        text, failed = check(pool(f"40080420:\t{self.FLASH_LOAD}"))
        self.assertTrue(failed)
        self.assertIn("code after reader at 0x40080420 loads 0x3f400020, switch_table", text)

    def test_a_constant_without_a_symbol_does_not_get_the_name_before_it(self):
        text, failed = check(pool(
            "40080420:\tl32r\ta2, 40080400 <reader-0x4> (3f40002c <switch_table+0xc>)",
            "40080423:\tl32r\ta2, 40080418 <reader+0x14> (3f400040 <switch_table+0x20>)"))
        self.assertTrue(failed)
        self.assertIn("0x3f40002c, switch_table+0xc in .rodata", text)
        self.assertIn("0x3f400040, no section", text)

    def test_a_literal_that_the_text_does_not_show_fails(self):
        firmware = Firmware([
            "40080404 l     F .rwtext.checked\t00000006 reader",
            "40080404:\tl32r\ta8, 40070000 <reader-0x10404>",
        ])
        text, failed = check(firmware)
        self.assertTrue(failed)
        self.assertIn("reader at 0x40080404 loads a literal outside the section", text)

    def test_a_firmware_without_checked_code_fails(self):
        # A new section name in esp-hal must not stop the check without an error.
        with self.assertRaises(StackError):
            check(Firmware([]))


def other_code(*instructions):
    """Return the report for a function outside the checked section."""
    return check(Firmware([
        "  0 .rodata       00000010  3f400020  3f400020  00001000  2**2",
        "  1 .rwtext.checked 00000100  40080400  40080400  00001400  2**2",
        "  2 .text         00000100  400d0020  400d0020  00002400  2**2",
        "400018b4 g       *ABS*\t00000000 Cache_Suspend_DCache",
        "400018c0 g       *ABS*\t00000000 Cache_Resume_DCache",
        "40001734 g       *ABS*\t00000000 Cache_Suspend_DCache_Autoload",
        "40080404 l     F .rwtext.checked\t00000020 <esp_hal::soc::cache::CacheGuard>::suspend",
        "400d0020 l     F .text\t00000040 caller",
        "Disassembly of section .text:",
        "400d0020 <caller>:",
        *(f"{0x400d0020 + 3 * index:x}:\t{text}" for index, text in enumerate(instructions)),
    ]))


class OtherCode(unittest.TestCase):
    SUSPEND = "l32r\ta8, 400d0000 <pool> (400018b4 <Cache_Suspend_DCache>)"
    RESUME = "l32r\ta8, 400d0004 <pool+0x4> (400018c0 <Cache_Resume_DCache>)"
    CALL = "callx8\ta8"

    def test_the_rule_ends_when_the_cache_resumes(self):
        text, failed = other_code(
            self.SUSPEND, self.CALL, "memw", "bnez\ta9, 400d0026 <caller+0x6>", self.RESUME, self.CALL,
            "l32r\ta2, 400d0008 <pool+0x8> (3f400020 <table>)", "retw.n")
        self.assertFalse(failed, text)

    def test_the_rule_applies_until_the_call_that_resumes(self):
        text, failed = other_code(
            self.SUSPEND, self.CALL, self.RESUME,
            "l32r\ta2, 400d0008 <pool+0x8> (3f400020 <table>)", self.CALL)
        self.assertTrue(failed)
        self.assertIn("with a cache off, at 0x400d0029 loads 0x3f400020", text)

    def test_code_that_leaves_with_a_cache_off_fails(self):
        for leave, expected in (
            ("beqz\ta2, 400d0050 <caller+0x30>", "jumps to 0x400d0050"),
            ("j\t400d0050 <caller+0x30>", "jumps to 0x400d0050"),
            ("call8\t400d0100 <helper>", "calls 0x400d0100"),
            ("retw.n", "leaves the code before the cache resumes with retw.n"),
        ):
            with self.subTest(leave):
                text, failed = other_code(self.SUSPEND, self.CALL, leave, self.RESUME, self.CALL)
                self.assertTrue(failed)
                self.assertIn(expected, text)

    def test_a_cache_that_does_not_resume_fails(self):
        text, failed = other_code(self.SUSPEND, self.CALL, "retw.n")
        self.assertTrue(failed)
        self.assertIn("suspends and does not resume 0x400018b4, Cache_Suspend_DCache", text)

    def test_only_checked_code_can_use_the_cache_guard(self):
        text, failed = other_code("call8\t40080404 <suspend>")
        self.assertTrue(failed)
        self.assertIn("uses 0x40080404, <esp_hal::soc::cache::CacheGuard>::suspend", text)

    def test_a_change_of_the_prefetch_is_permitted(self):
        text, failed = other_code(
            "l32r\ta8, 400d0000 <pool> (40001734 <Cache_Suspend_DCache_Autoload>)", self.CALL)
        self.assertFalse(failed, text)
        self.assertIn("and 0 other function(s)", text)


class Policy(unittest.TestCase):
    def test_the_committed_allow_list_is_complete(self):
        for chip in FLASH:
            for entry in load_allow_list(ALLOW_LIST, chip, FLASH, "chip", ALLOW_KEYS):
                self.assertRegex(entry["issue"], r"^https://github\.com/xila-project/")

    def test_an_entry_needs_a_reason_and_a_known_chip(self):
        entry = ('[[allow]]\nchips = ["{}"]\nfunction = "f"\nsymbol = "s"\n'
                 'issue = "https://github.com/xila-project/platforms/issues/439"\n')
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "allow.toml"
            path.write_text(entry.format("esp32"), encoding="utf-8")
            with self.assertRaisesRegex(StackError, "an entry has no reason"):
                load_allow_list(path, "esp32", FLASH, "chip", ALLOW_KEYS)
            path.write_text(entry.format("esp32c3") + 'reason = "r"\n', encoding="utf-8")
            with self.assertRaisesRegex(StackError, "unknown chip esp32c3"):
                load_allow_list(path, "esp32", FLASH, "chip", ALLOW_KEYS)

    def test_the_command_fails_for_the_bad_case_only(self):
        for case, status in (("ram_references", 0), ("flash_references", 1)):
            with self.subTest(case), contextlib.redirect_stdout(io.StringIO()), \
                    mock.patch.object(
                        flash_cache_references, "read_firmware", return_value=load(case)):
                self.assertEqual(flash_cache_references.main(
                    ["--objdump", "objdump", "--chip", "esp32", "firmware.elf"]), status)

    def test_each_xtensa_build_runs_the_check(self):
        text = SCRIPT.read_text(encoding="utf-8")
        build = text[text.index("\nbuild_xtensa() {"):text.index("\nbuild_riscv() {")]
        self.assertIn("tools/ci/flash_cache_references.py --objdump", build)


if __name__ == "__main__":
    unittest.main()
