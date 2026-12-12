"""Fixtures for check_esp32_atomics.awk. The tests read no firmware."""

import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

PROGRAM = Path(__file__).with_name("check_esp32_atomics.awk")
ALLOWED = "xila_esp32_hardware_compare_and_set"
INTERPRETERS = [name for name in ("gawk", "mawk", "awk") if shutil.which(name)]

# A function of the allowed name: it is the only legal user of the instruction.
ALLOWED_SYMBOL = f"40100000 00000020 T {ALLOWED}\n"
ALLOWED_CODE = f"""\
40100000 <{ALLOWED}>:
40100000:\tentry\ta1, 32
40100003:\twsr.scompare1\ta2
40100006:\ts32c1i\ta3, a4, 0
4010000a:\tretw.n
"""

# Interrupt context handlers that save and restore SCOMPARE1.
CONTEXT_SYMBOLS = "40101000 00000010 T save_context\n40102000 00000010 T restore_context\n"
CONTEXT_CODE = """\
40101000 <save_context>:
40101000:\trsr.scompare1\ta2
40102000 <restore_context>:
40102000:\twsr.scompare1\ta2
"""

# Code of a precompiled library function in the allow list.
ELOOP_SYMBOL = "40103000 00000010 T eloop_run\n"
ELOOP_CODE = """\
40103000 <eloop_run>:
40103000:\tentry\ta1, 32
40103003:\twsr.scompare1\ta2
40103006:\ts32c1i\ta3, a4, 0
"""

# A Rust function of 0x33 bytes. Data follows it. The disassembler decodes the
# data as code, and it looks like a compare-and-set pair. This is the false
# positive that Rust drop glue caused.
RUST_SYMBOL = "40104000 00000033 t _RNvCs1_4core3ptr13drop_in_place\n"
RUST_CODE = """\
40104000 <_RNvCs1_4core3ptr13drop_in_place>:
40104000:\tentry\ta1, 32
40104033:\twsr.scompare1\ta2
40104036:\ts32c1i\ta3, a4, 0
"""

# A C function of 0x10 bytes. The function that follows it in the same object
# is static and has no symbol, so the disassembler lists it under this name. It
# starts with `entry a1` and holds a compare-and-set pair.
C_SYMBOL = "40105000 00000010 t ram_set_pbus_reg\n"
C_CODE = """\
40105000 <ram_set_pbus_reg>:
40105000:\tentry\ta1, 32
40105003:\tretw.n
40105010:\tentry\ta1, 32
40105013:\twsr.scompare1\ta2
40105016:\ts32c1i\ta3, a4, 0
"""


def run_program(interpreter, symbols, disassembly):
    with tempfile.TemporaryDirectory() as directory:
        symbols_path = Path(directory, "symbols")
        disassembly_path = Path(directory, "disassembly")
        symbols_path.write_text(symbols)
        disassembly_path.write_text(disassembly)
        result = subprocess.run(
            [interpreter, "-v", f"allowed={ALLOWED}", "-f", str(PROGRAM), symbols_path, disassembly_path],
            capture_output=True,
            text=True,
            check=True,
        )
    return result.stdout.splitlines()


class CheckEsp32AtomicsTests(unittest.TestCase):
    def check(self, symbols, disassembly):
        """Run the program with every awk interpreter and require equal output."""
        outputs = {name: run_program(name, symbols, disassembly) for name in INTERPRETERS}
        first = next(iter(outputs.values()))
        for name, output in outputs.items():
            self.assertEqual(output, first, f"{name} differs")
        return first

    def test_interpreter_available(self):
        self.assertTrue(INTERPRETERS)

    def test_allowed_function_only(self):
        self.assertEqual(self.check(ALLOWED_SYMBOL, ALLOWED_CODE), [])

    def test_missing_allowed_function(self):
        self.assertEqual(
            self.check(RUST_SYMBOL, RUST_CODE),
            [f"(no use in {ALLOWED})"],
        )

    def test_rust_data_after_function_is_ignored(self):
        self.assertEqual(
            self.check(ALLOWED_SYMBOL + RUST_SYMBOL, ALLOWED_CODE + RUST_CODE),
            [],
        )

    def test_c_code_after_symbol_size_is_checked(self):
        self.assertEqual(
            self.check(ALLOWED_SYMBOL + C_SYMBOL, ALLOWED_CODE + C_CODE),
            ["ram_set_pbus_reg"],
        )

    def test_precompiled_function_needs_context_handling(self):
        self.assertEqual(
            self.check(ALLOWED_SYMBOL + ELOOP_SYMBOL, ALLOWED_CODE + ELOOP_CODE),
            ["(interrupt context does not save and restore SCOMPARE1)"],
        )

    def test_precompiled_function_with_context_handling(self):
        self.assertEqual(
            self.check(
                ALLOWED_SYMBOL + ELOOP_SYMBOL + CONTEXT_SYMBOLS,
                ALLOWED_CODE + ELOOP_CODE + CONTEXT_CODE,
            ),
            [],
        )


if __name__ == "__main__":
    unittest.main()
