"""Tests of the ESP32 compare-and-set filter of tools/dev/build_espressif_image.sh.

Each case of tools/dev/atomics is assembled with `xtensa-esp32-elf-as` when an
Xtensa toolchain is installed (as after `mise run setup:espressif-rust`) and
disassembled with `xtensa-esp32-elf-objdump`; a case with a `.ld` file is also
linked with `xtensa-esp32-elf-ld`, like the firmware, so that its `.literal`
sections merge into `.text`. Without a toolchain, as in CI, the checked-in
objdump output of the same source is used. The filter itself is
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
    """Return the (assembler, linker, objdump) of an installed Xtensa ESP32 toolchain, if any."""
    assembler = shutil.which("xtensa-esp32-elf-as")
    objdump = shutil.which("xtensa-esp32-elf-objdump")
    if assembler and objdump:
        assembler = Path(assembler)
        return str(assembler), str(assembler.with_name("xtensa-esp32-elf-ld")), objdump
    # The rustup `esp` toolchain carries them under xtensa-esp-elf.
    pattern = ".rustup/toolchains/*/xtensa-esp-elf/*/xtensa-esp-elf/bin/xtensa-esp32-elf-as"
    for candidate in sorted(Path.home().glob(pattern)):
        objdump = candidate.with_name("xtensa-esp32-elf-objdump")
        if objdump.is_file():
            return str(candidate), str(candidate.with_name("xtensa-esp32-elf-ld")), str(objdump)
    return None


class Esp32Atomics(unittest.TestCase):
    def filter(self, case):
        """Run the awk filter on the objdump output of a case.

        Return the filter output, the disassembly it read and the filter's
        report of the skipped data runs on stderr.
        """
        tools = xtensa_tools()
        if tools:
            with tempfile.TemporaryDirectory() as directory:
                object_file = Path(directory) / f"{case}.o"
                subprocess.run(
                    [tools[0], "-o", str(object_file), str(FIXTURES / f"{case}.S")],
                    check=True,
                )
                # A case with a linker script links like the firmware, which
                # merges the literal pools into the text section.
                linker_script = FIXTURES / f"{case}.ld"
                image = object_file
                if linker_script.is_file():
                    image = Path(directory) / f"{case}.elf"
                    subprocess.run(
                        [tools[1], "-T", str(linker_script), "-o", str(image), str(object_file)],
                        check=True,
                    )
                symbols = subprocess.run(
                    [tools[2], "-t", str(image)],
                    check=True, capture_output=True, text=True,
                ).stdout
                disassembly = subprocess.run(
                    [tools[2], "-d", "--no-show-raw-insn", str(image)],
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
            result = subprocess.run(
                ["awk", "-v", f"allowed={ALLOWED}", "-f", str(AWK),
                 str(symbols_file), str(disassembly_file)],
                check=True, capture_output=True, text=True,
            )
        return result.stdout, disassembly, result.stderr

    def test_the_build_script_runs_the_filter_file(self):
        self.assertIn("esp32_atomics.awk", SCRIPT.read_text(encoding="utf-8"))

    def test_a_real_compare_and_set_is_reported(self):
        output, disassembly, _ = self.filter("compare_and_set")
        # The third operand of S32C1I is the byte offset of the access, here
        # 40, not a shift: the filter must not drop it as an invalid encoding.
        self.assertIn("s32c1i\ta4, a2, 40", disassembly)
        self.assertIn("real_compare_and_set", output.splitlines())
        # The allowed function also uses the instruction, with the largest
        # byte offset: it is whitelisted, and its use satisfies the check.
        self.assertIn(f"s32c1i\ta5, a3, 0x3fc", disassembly)
        self.assertNotIn(ALLOWED, output)
        self.assertNotIn("(no use in", output)

    def test_each_reported_use_shows_its_instructions(self):
        output, _, report = self.filter("compare_and_set")
        # The log of a failed build then shows the code of the use. The
        # function names stay the only output that fails the build.
        self.assertEqual(output.splitlines(), ["real_compare_and_set"])
        self.assertIn("esp32_atomics: use in real_compare_and_set (symbol at ", report)
        self.assertIn("wsr.scompare1\ta2", report)
        self.assertIn("s32c1i\ta4, a2, 40", report)
        # The allowed function is not an offender and gets no report.
        self.assertNotIn(f"use in {ALLOWED}", report)

    def test_a_literal_pool_is_not_reported(self):
        output, disassembly, _ = self.filter("literal_pool")
        # Pool bytes past the end of the function's code decode as
        # WSR.SCOMPARE1 + S32C1I with a byte offset of 28, which the previous
        # operand-value filter counted as a real use.
        self.assertIn("s32c1i\ta4, a2, 28", disassembly)
        self.assertNotIn("_RNvCs1_4pool5owner", output)
        # The allowed function uses the instruction in its own code, so the
        # check finds no offender at all.
        self.assertEqual(output.splitlines(), [])

    def test_a_literal_label_run_is_data(self):
        output, disassembly, report = self.filter("literal_label")
        # esp-rtos 0.5.0 names its literal pool with a `.literal` label: the
        # symbol has the size 0 and no function flag, and the linked ELF
        # merges the pool into the text section, so the disassembler decodes
        # the pool bytes under the label as WSR.SCOMPARE1 + S32C1I with a
        # byte offset of 28, the same bytes as the real pair below.
        self.assertIn("wsr.scompare1\ta2", disassembly)
        self.assertIn("s32c1i\ta4, a2, 28", disassembly)
        # The real compare-and-set in the code of real_compare_and_set is
        # still reported...
        self.assertIn("s32c1i\ta4, a2, 40", disassembly)
        self.assertIn("real_compare_and_set", output.splitlines())
        # ...and the pool under the `.literal` label is not an offender: the
        # filter skipped the data run and reported it on stderr.
        self.assertNotIn("idle_hook_fn", output)
        self.assertNotIn("_RNvCs1_4pool5owner", output)
        self.assertNotIn("(no use in", output)
        self.assertIn("skipped 1 data runs", report)

    def test_words_that_l32r_loads_are_not_reported(self):
        output, disassembly, report = self.filter("literal_words")
        # The pool after the clone function decodes as ENTRY, which restarts
        # the scan, and as WSR.SCOMPARE1 + S32C1I.
        self.assertIn("s32c1i\ta4, a2, 28", disassembly)
        self.assertNotIn("_RNvCs1_4pool5clone", output)
        self.assertIn("ignored 1 pairs in literal words", report)
        # The real use is still reported.
        self.assertIn("s32c1i\ta4, a2, 40", disassembly)
        self.assertEqual(output.splitlines(), ["real_compare_and_set"])

    def test_literal_words_hide_only_what_is_outside_each_function(self):
        output, _, report = self.filter("literal_limits")
        # Reported: the two real pairs in functions, although bytes in the
        # size of another function decode as L32R of them, and the two pairs
        # that end and start beside a literal word, the first although bytes
        # outside each size decode as L32R of it. Ignored: the two pairs of
        # bytes with one instruction in a literal word, the second only with
        # its last byte.
        self.assertEqual(output.splitlines(), [
            "_RNvCs1_6limits5after",
            "_RNvCs1_6limits6before",
            "real_compare_and_set",
            "split_compare_and_set",
        ])
        self.assertIn("ignored 2 pairs in literal words", report)

    def test_runs_at_unflagged_labels_are_scanned(self):
        output, disassembly, _ = self.filter("unknown_labels")
        # A global function without `.type` has no F flag in the symbol
        # table, and a named local label inside a typed function opens its
        # own run in the disassembly. Both hold a real compare-and-set, so
        # both names must be reported: an unknown label is scanned, and can
        # only cause a visible false positive, never a missed use.
        self.assertIn("s32c1i\ta4, a2, 8", disassembly)
        self.assertIn("s32c1i\ta4, a2, 12", disassembly)
        self.assertIn("untyped_compare_and_set", output.splitlines())
        self.assertIn("retry", output.splitlines())
        # A named local label between WSR.SCOMPARE1 and S32C1I does not end
        # the window: the use counts for the function that wrote SCOMPARE1.
        self.assertIn("s32c1i\ta4, a2, 16", disassembly)
        self.assertIn("split_compare_and_set", output.splitlines())
        self.assertNotIn("again", output.splitlines())
        self.assertNotIn(ALLOWED, output)
        self.assertNotIn("(no use in", output)

    def test_code_after_a_c_symbol_is_reported(self):
        output, disassembly, _ = self.filter("static_c_function")
        # The static function has no symbol, so the disassembler lists its
        # code under the C symbol before it, past the size of that symbol.
        # The size limit applies to Rust symbols only, so the use is found.
        self.assertIn("s32c1i\ta4, a2, 8", disassembly)
        self.assertIn("c_library_function", output.splitlines())
        self.assertNotIn(ALLOWED, output)

    def test_a_function_without_a_symbol_after_a_rust_function_is_reported(self):
        output, disassembly, report = self.filter("static_function_after_rust")
        # The static function follows a Rust symbol past its size. Its ENTRY
        # instruction starts code again. `_ResetVector` is not a Rust name,
        # so its size does not limit the check. The names come out sorted.
        self.assertIn("s32c1i\ta4, a2, 8", disassembly)
        self.assertIn("s32c1i\ta4, a2, 12", disassembly)
        self.assertEqual(output.splitlines(), ["_RNvCs1_4pool5owner", "_ResetVector"])
        # The report tells that the use is not in the code of the Rust symbol.
        self.assertRegex(
            report,
            r"use in _RNvCs1_4pool5owner \(symbol at [0-9a-f]+, \d+ bytes, write after its end, "
            r"code again from `entry a1` at [0-9a-f]+:\)",
        )

    def test_a_function_without_a_size_is_reported(self):
        output, disassembly, _ = self.filter("size_zero")
        # The symbol table gives the size 0: the size is unknown, so every
        # byte of the function's run counts as code.
        self.assertIn("s32c1i\ta4, a2, 40", disassembly)
        self.assertIn("unsized_compare_and_set", output.splitlines())
        self.assertNotIn(ALLOWED, output)


if __name__ == "__main__":
    unittest.main()
