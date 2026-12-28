"""Tests of the check of the code that runs with the flash cache off.

`tools/dev/flash_cache` holds one good and one bad case for the ESP32. An
installed Xtensa toolchain assembles, links and disassembles them. Without a
toolchain, as in the continuous integration, the tests read the stored `objdump`
output of the same ELF files. After a change of a case, write its output again:

    xtensa-esp32-elf-as -o CASE.o CASE.S
    xtensa-esp32-elf-ld -T link.ld -o CASE.elf CASE.o
    xtensa-esp32-elf-objdump -h -t --demangle CASE.elf > CASE.objdump
    xtensa-esp32-elf-objdump -s -j .rodata -j .data -j .rwtext.checked -j .rwtext CASE.elf \
        >> CASE.objdump
    xtensa-esp32-elf-objdump -d --no-show-raw-insn CASE.elf >> CASE.objdump
    sed -i 's/ *$//' CASE.objdump

`CASE.again.objdump` is the part that the check decodes again. TARGET is the target
of the jump over the padding byte, which `CASE.objdump` shows:

    xtensa-esp32-elf-objdump -d --no-show-raw-insn -j .rwtext.checked \
        --start-address=TARGET CASE.elf | sed 's/ *$//' > CASE.again.objdump
"""

import contextlib
import io
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

import flash_cache_references
from flash_cache_references import FLASH, RESTRICTED, Firmware, allowed_references
from stack_frames import StackError
from test_espressif_atomics import xtensa_tools

ROOT = Path(__file__).resolve().parents[2]
CASES = ROOT / "tools" / "dev" / "flash_cache"
SCRIPT = ROOT / "tools" / "dev" / "build_espressif_image.sh"


def stored(case):
    """Return the firmware of a case from its stored output, as objdump first shows it."""
    return Firmware((CASES / f"{case}.objdump").read_text(encoding="utf-8").splitlines())


def load(case):
    """Return the firmware of a case."""
    tools = xtensa_tools()
    if tools is None:
        firmware = stored(case)
        firmware.decode_again(lambda start, end: (
            (CASES / f"{case}.again.objdump").read_text(encoding="utf-8").splitlines()))
        return firmware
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


def firmware(*instructions, literal="3f400020", section=".rwtext.checked"):
    """Return a firmware with one function in `section` and one literal word before it."""
    word = bytes.fromhex(literal)[::-1].hex()
    return Firmware([
        "  0 .rodata       00000010  3f400020  3f400020  00001000  2**2",
        "  1 .rwtext.checked 00000100  40080400  40080400  00001400  2**2",
        "  2 .rwtext       00000100  40080500  40080500  00001500  2**2",
        "3f400020 l     O .rodata\t00000010 switch_table",
        "400018b4 g       *ABS*\t00000000 Cache_Suspend_DCache",
        "40001734 g       *ABS*\t00000000 Cache_Suspend_DCache_Autoload",
        "40080404 l     F .rwtext.checked\t00000010 <esp_hal::soc::cache::CacheGuard>::suspend",
        "40080504 l     F .rwtext\t00000010 other_code",
        "Contents of section .rwtext.checked:",
        f" 40080400 {word} 00000000 00000000 00000000  @..?............",
        "Disassembly of section .rwtext.checked:",
        *([] if section == ".rwtext.checked" else ["40080404:\tretw.n"]),
        f"Disassembly of section {section}:",
        *(f"{(0x40080404 if section == '.rwtext.checked' else 0x40080504) + 3 * index:x}:\t{text}"
          for index, text in enumerate(instructions)),
    ])


class Cases(unittest.TestCase):
    def test_references_to_ram_and_rom_pass(self):
        text, failed = check(load("ram_references"))
        self.assertFalse(failed, text)
        self.assertEqual(text, "Flash cache: checked 3 functions of .rwtext.checked")

    def test_the_stored_output_has_padding_that_decodes_as_code(self):
        stored = (CASES / "ram_references.objdump").read_text(encoding="utf-8")
        self.assertRegex(stored, r"l32r\ta0, 4007[0-9a-f]{4} <[^>]*>\n")
        stored = (CASES / "flash_references.objdump").read_text(encoding="utf-8")
        self.assertNotIn("(3f400028", stored)

    def test_a_flash_constant_and_unchecked_code_fail_with_their_names(self):
        text, failed = check(load("flash_references"))
        self.assertTrue(failed)
        self.assertRegex(
            text, r"ERROR: erase_sector at 0x\w+ loads 0x3f400024, switch_table\+0x4 in \.rodata\n")
        self.assertRegex(
            text, r"ERROR: erase_sector at 0x\w+ calls 0x\w+, unchecked_helper in \.rwtext\n")
        # A padding byte hides these two instructions from the first disassembly.
        self.assertRegex(
            text, r"ERROR: esp_rom_spiflash_erase_sector at 0x\w+ loads 0x3f400028, "
            r"switch_table\+0x8 in \.rodata\n")
        self.assertRegex(
            text, r"ERROR: esp_rom_spiflash_erase_sector at 0x\w+ calls 0x\w+, "
            r"unchecked_helper in \.rwtext\n")
        self.assertRegex(
            text, r"ERROR: erase_from_other_code\+0x3 in \.rwtext at 0x\w+ "
            r"uses 0x\w+, esp_rom_spiflash_erase_sector\n")
        for section in (".rodata", ".data"):
            self.assertRegex(
                text, rf"ERROR: \w+_table\S* in \{section} at 0x\w+ "
                r"holds 0x\w+, esp_rom_spiflash_erase_sector\n")
        self.assertIn("Error: 7 wrong reference(s)", text)

    def test_an_allow_list_entry_permits_only_its_symbol(self):
        entry = {"function": "erase_sector", "symbol": "switch_table", "issue": "an issue"}
        text, failed = check(load("flash_references"), [entry])
        self.assertTrue(failed)
        self.assertIn("allowed: erase_sector", text)
        self.assertIn("(an issue)", text)
        self.assertIn("Error: 5 wrong reference(s)", text)

    def test_the_first_disassembly_does_not_show_a_call_after_a_padding_byte(self):
        text, _ = check(stored("flash_references"))
        self.assertNotIn("esp_rom_spiflash_erase_sector at", text)
        self.assertIn("a literal at", text)

    def test_an_unused_entry_prints_a_note(self):
        entry = {"function": "erase_sector", "symbol": "switch_table", "issue": "an issue"}
        text, failed = check(load("ram_references"), [entry])
        self.assertFalse(failed)
        self.assertIn("Note: no reference matches `erase_sector` and `switch_table`", text)


class Disassembly(unittest.TestCase):
    LOAD = "l32r\ta8, 40080400 <suspend-0x4> (3f400020 <switch_table>)"

    def test_a_literal_word_has_the_name_of_each_function_that_loads_it(self):
        text, failed = check(firmware(self.LOAD))
        self.assertTrue(failed)
        self.assertIn("CacheGuard>::suspend at 0x40080404 loads 0x3f400020, switch_table", text)

    def test_a_literal_word_without_a_load_fails(self):
        self.assertIn("a literal at 0x40080400 loads 0x3f400020", check(firmware("retw.n"))[0])

    def test_a_constant_without_a_symbol_does_not_get_the_name_before_it(self):
        self.assertIn("0x3f400040, no section", check(firmware("retw.n", literal="3f400040"))[0])

    def test_a_literal_in_another_section_fails(self):
        text, failed = check(firmware("l32r\ta8, 40080500 <other_code-0x4> (0)", literal="00000000"))
        self.assertTrue(failed)
        self.assertIn("a literal in .rwtext", text)

    def test_only_a_branch_into_an_instruction_decodes_again(self):
        def refuse(start, end):
            self.fail(f"decoded {start:#x} to {end:#x} again")

        for operands in ("40080407 <suspend+0x3>", "40080404 <suspend>", "40080520 <other_code+0x1c>"):
            with self.subTest(operands):
                shown = firmware(f"beqz\ta2, {operands}", "j\t40080407 <suspend+0x3>", "retw.n")
                shown.decode_again(refuse)
                self.assertEqual(len(shown.instructions), 3)

    def test_the_code_from_the_branch_target_replaces_the_code_after_the_padding(self):
        shown = firmware("bnez.n\ta2, 40080408 <suspend+0x4>", "lsi\tf0, a1, 0x3f4", "retw.n")
        ranges = []

        def disassemble(start, end):
            ranges.append((start, end))
            return ["40080408 <suspend+0x4>:", "40080408:\tcall8\t40080504 <other_code>"]

        shown.decode_again(disassemble)
        self.assertEqual(ranges, [(0x40080408, 0x40080414)])
        self.assertEqual(sorted(shown.instructions), [0x40080404, 0x40080408])
        self.assertIn("suspend at 0x40080408 calls 0x40080504, other_code in .rwtext", check(shown)[0])
        with self.assertRaisesRegex(StackError, "no instruction at 0x40080408"):
            firmware("j\t40080408 <suspend+0x4>", "retw.n").decode_again(lambda start, end: [])

    def test_a_wrong_branch_does_not_remove_a_call(self):
        shown = firmware("bnez.n\ta2, 40080408 <suspend+0x4>", "call8\t40080504 <other_code>", "retw.n")
        shown.decode_again(lambda start, end: ["40080408:\tadd.n\ta2, a3, a4"])
        self.assertNotIn(0x40080407, shown.instructions)
        self.assertIn("suspend at 0x40080407 calls 0x40080504, other_code in .rwtext", check(shown)[0])

    def test_an_output_that_the_parser_does_not_know_is_an_error(self):
        for name, unknown in {
            "no instruction": firmware(literal="00000000"),
            "call without a symbol": firmware("call8\t0x40080520", literal="00000000"),
            "load without a symbol": firmware("l32r\ta8, 0x40080400", literal="00000000"),
            "raw bytes": firmware("218000        \tl32r\ta8, 40080400 <x>", literal="00000000"),
            "no section": Firmware([]),
        }.items():
            with self.subTest(name), self.assertRaises(StackError):
                check(unknown)
        no_bytes = firmware("retw.n")
        no_bytes.words = {}
        with self.assertRaises(StackError):
            check(no_bytes)


class OtherCode(unittest.TestCase):
    def report(self, instruction, allowed=()):
        return check(firmware(instruction, literal="00000000", section=".rwtext"), allowed)

    def test_a_restricted_function_needs_an_entry(self):
        load = "l32r\ta8, 40080500 <other_code-0x4> (400018b4 <Cache_Suspend_DCache>)"
        text, failed = self.report(load)
        self.assertTrue(failed)
        self.assertIn("other_code in .rwtext at 0x40080504 uses 0x400018b4, Cache_Suspend_DCache", text)
        entry = {"function": "other_code", "symbol": "Cache_Suspend_DCache", "issue": "an issue"}
        self.assertFalse(self.report(load, [entry])[1])

    def test_the_cache_guard_is_restricted_and_the_prefetch_is_not(self):
        self.assertTrue(self.report("call8\t40080404 <suspend>")[1])
        self.assertFalse(self.report(
            "l32r\ta8, 40080500 <pool> (40001734 <Cache_Suspend_DCache_Autoload>)")[1])

    def test_a_literal_word_that_decodes_as_a_call_is_not_code(self):
        call = "call8\t40080404 <suspend>"
        # `other_code` has 16 bytes, and each instruction here has 3.
        inside = check(firmware(*["nop"] * 5, call, literal="00000000", section=".rwtext"))
        self.assertIn("other_code+0xf in .rwtext", inside[0])
        outside = check(firmware(*["nop"] * 6, call, literal="00000000", section=".rwtext"))
        self.assertFalse(outside[1], outside[0])

    def test_the_names_of_the_restricted_functions(self):
        for name in (
            "Cache_Read_Disable_rom", "rom_Cache_Suspend_ICache", "rom_Cache_Freeze_DCache_Enable",
            "_esp_rom_spiflash_write", "esp_rom_spiflash_unlock", "esp_rom_spiflash_common_cmd",
            "esp_rom_opiflash_read_raw", "esp_rom_spi_flash_send_resume", "rom_esp_flash_erase_region",
            "esp_flash_read", "spi_flash_disable_cache", "spi_flash_erase_range", "SPI_chip_erase",
            "SPI_block_erase", "_SPIEraseArea", "SPIUnlock", "SPI_Common_Command", "dfu_flash_program",
            "memspi_host_erase_sector",
            "esp_hal::soc::cache::suspend_caches",
            "<esp_hal::soc::cache::CacheGuard>::suspend_for_flush",
        ):
            self.assertRegex(name, RESTRICTED)
        for name in (
            "Cache_Resume_DCache", "Cache_Disable_ICache_Autoload", "cache_dbus_mmu_set",
            "esp_rom_opiflash_exec_cmd", "esp_rom_opiflash_pin_config", "esp_rom_spiflash_config_clk",
            "esp_rom_spiflash_select_qio_pins", "SPI0", "ieee80211_recycle_cache_eb",
        ):
            self.assertNotRegex(name, RESTRICTED)


class Policy(unittest.TestCase):
    def test_the_committed_allow_list_is_for_the_present_esp_hal(self):
        for chip in FLASH:
            for entry in allowed_references(chip):
                self.assertRegex(entry["issue"], r"^https://github\.com/xila-project/")

    def test_an_entry_needs_a_reason_and_the_present_esp_hal(self):
        entry = ('[[allow]]\nchips = ["esp32"]\nfunction = "f"\nsymbol = "s"\nesp_hal = "1.3.0"\n'
                 'issue = "https://github.com/xila-project/platforms/issues/439"\n')
        with tempfile.TemporaryDirectory() as directory:
            path, lock = Path(directory) / "allow.toml", Path(directory) / "Cargo.lock"
            lock.write_text('[[package]]\nname = "esp-hal"\nversion = "1.4.0"\n', encoding="utf-8")
            path.write_text(entry, encoding="utf-8")
            with self.assertRaisesRegex(StackError, "an entry has no reason"):
                allowed_references("esp32", path, lock)
            path.write_text(entry + 'reason = "r"\n', encoding="utf-8")
            with self.assertRaisesRegex(StackError, "for esp-hal 1.3.0, and Cargo.lock has 1.4.0"):
                allowed_references("esp32", path, lock)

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
