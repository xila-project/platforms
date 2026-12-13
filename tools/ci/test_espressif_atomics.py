"""Tests of the ESP32 compare-and-set filter of tools/dev/build_espressif_image.sh.

Each case of tools/dev/atomics is assembled with `xtensa-esp32-elf-as` when an
Xtensa toolchain is installed (as after `mise run setup:espressif-rust`) and
disassembled with `xtensa-esp32-elf-objdump`; without one, as in CI, the
checked-in objdump output of the same source is used. The filter itself is
tools/dev/esp32_atomics.awk.
"""

import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "tools" / "dev" / "build_espressif_image.sh"
AWK = ROOT / "tools" / "dev" / "esp32_atomics.awk"
FIXTURES = ROOT / "tools" / "dev" / "atomics"
ALLOWED = "xila_esp32_hardware_compare_and_set"


def xtensa_tools():
    """Return the (assembler, objdump) of an installed Xtensa ESP32 toolchain, if any."""
    assembler = shutil.which("xtensa-esp32-elf-as")
    objdump = shutil.which("xtensa-esp32-elf-objdump")
    if assembler and objdump:
        return assembler, objdump
    # The rustup `esp` toolchain carries them under xtensa-esp-elf.
    pattern = ".rustup/toolchains/*/xtensa-esp-elf/*/xtensa-esp-elf/bin/xtensa-esp32-elf-as"
    for candidate in sorted(Path.home().glob(pattern)):
        objdump = candidate.with_name("xtensa-esp32-elf-objdump")
        if objdump.is_file():
            return str(candidate), str(objdump)
    return None


class Esp32Atomics(unittest.TestCase):
    def filter(self, case):
        """Run the awk filter on the objdump output of a case.

        Return the filter output and the disassembly it read.
        """
        tools = xtensa_tools()
        if tools:
            with tempfile.TemporaryDirectory() as directory:
                object_file = Path(directory) / f"{case}.o"
                subprocess.run(
                    [tools[0], "-o", str(object_file), str(FIXTURES / f"{case}.S")],
                    check=True,
                )
                symbols = subprocess.run(
                    [tools[1], "-t", str(object_file)],
                    check=True, capture_output=True, text=True,
                ).stdout
                disassembly = subprocess.run(
                    [tools[1], "-d", "--no-show-raw-insn", str(object_file)],
                    check=True, capture_output=True, text=True,
                ).stdout
        else:
            symbols = (FIXTURES / f"{case}.sym").read_text(encoding="utf-8")
            disassembly = (FIXTURES / f"{case}.disasm").read_text(encoding="utf-8")
        with tempfile.TemporaryDirectory() as directory:
            symbols_file = Path(directory) / "symbols"
            disassembly_file = Path(directory) / "disassembly"
            symbols_file.write_text(symbols, encoding="utf-8")
            disassembly_file.write_text(disassembly, encoding="utf-8")
            output = subprocess.run(
                ["awk", "-v", f"allowed={ALLOWED}", "-f", str(AWK),
                 str(symbols_file), str(disassembly_file)],
                check=True, capture_output=True, text=True,
            ).stdout
        return output, disassembly

    def test_the_build_script_runs_the_filter_file(self):
        self.assertIn("esp32_atomics.awk", SCRIPT.read_text(encoding="utf-8"))

    def test_a_real_compare_and_set_is_reported(self):
        output, disassembly = self.filter("compare_and_set")
        # The third operand of S32C1I is the byte offset of the access, here
        # 40, not a shift: the filter must not drop it as an invalid encoding.
        self.assertIn("s32c1i\ta4, a2, 40", disassembly)
        self.assertIn("real_compare_and_set", output.splitlines())
        # The allowed function also uses the instruction, with the largest
        # byte offset: it is whitelisted, and its use satisfies the check.
        self.assertIn(f"s32c1i\ta5, a3, 0x3fc", disassembly)
        self.assertNotIn(ALLOWED, output)
        self.assertNotIn("(no use in", output)

    def test_a_literal_pool_is_not_reported(self):
        output, disassembly = self.filter("literal_pool")
        # Pool bytes past the end of the function's code decode as
        # WSR.SCOMPARE1 + S32C1I with a byte offset of 28, which the previous
        # operand-value filter counted as a real use.
        self.assertIn("s32c1i\ta4, a2, 28", disassembly)
        self.assertNotIn("_RNvCs1_4pool5owner", output)
        # The allowed function uses the instruction in its own code, so the
        # check finds no offender at all.
        self.assertEqual(output.splitlines(), [])

    def test_code_after_a_c_symbol_is_reported(self):
        output, disassembly = self.filter("static_c_function")
        # The static function has no symbol, so the disassembler lists its
        # code under the C symbol before it, past the size of that symbol.
        # The size limit applies to Rust symbols only, so the use is found.
        self.assertIn("s32c1i\ta4, a2, 8", disassembly)
        self.assertIn("c_library_function", output.splitlines())
        self.assertNotIn(ALLOWED, output)

    def test_a_function_without_a_size_is_reported(self):
        output, disassembly = self.filter("size_zero")
        # The symbol table gives the size 0: the size is unknown, so every
        # byte of the function's run counts as code.
        self.assertIn("s32c1i\ta4, a2, 40", disassembly)
        self.assertIn("unsized_compare_and_set", output.splitlines())
        self.assertNotIn(ALLOWED, output)


if __name__ == "__main__":
    unittest.main()
