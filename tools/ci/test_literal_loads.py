"""Tests of the literal load filter of tools/dev/build_espressif_image.sh.

The filter, tools/dev/literal_loads.awk, reads the build output with the
machine code that `-C llvm-args=-print-after=finalize-isel` prints and fails on
an 8-bit or 16-bit load from the constant pool (xila-project/platforms#432).
The fixtures copy the shape of the machine code of Espressif Rust 1.100.0.0.
"""

import shutil
import subprocess
import textwrap
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
AWK = ROOT / "tools" / "dev" / "literal_loads.awk"


def function(name, *instructions):
    """Return the machine code of one function after instruction selection."""
    body = "\n".join(f"  {instruction}" for instruction in instructions)
    return textwrap.dedent(
        f"""\
        # *** IR Dump After Finalize ISel and expand pseudo-instructions (finalize-isel) ***:
        # Machine code for function {name}: IsSSA, TracksLiveness
        Constant Pool:
          cp#0: @_RNvCs0_7example1G, align=4

        bb.0 (%ir-block.0):
        """
    ) + body + f"\n\n# End machine code for function {name}.\n\n"


def wrong_load(instruction, size):
    """Return a function that reads part of a literal with `instruction`."""
    return function(
        "byte_of_address",
        "%0:ar = L32R %const.0",
        f"%1:ar = {instruction} killed %0:ar, 0 :: (load ({size}) from constant-pool, align 4)",
        "$a2 = COPY %1:ar",
        "RETW_N implicit $a0, implicit $a2",
    )


CORRECT = function(
    "address",
    "%0:ar = L32R %const.0 :: (load (s32) from constant-pool)",
    "$a2 = COPY %0:ar",
    "RETW_N implicit $a0, implicit $a2",
)

DIAGNOSTIC = textwrap.dedent(
    """\
    warning: unused variable: `value`
      --> src/lib.rs:4:9
       |
    4  |     let value = 1;
       |         ^^^^^ help: if this is intentional, prefix it with an underscore: `_value`
       |
       = note: `#[warn(unused_variables)]` on by default
    """
)


def run(text):
    """Run the filter on `text` and return the completed process."""
    awk = shutil.which("awk")
    if awk is None:
        raise unittest.SkipTest("awk is not installed")
    return subprocess.run(
        [awk, "-f", str(AWK)],
        input=text,
        capture_output=True,
        text=True,
        check=False,
    )


class LiteralLoadsTest(unittest.TestCase):
    def test_narrow_loads_from_the_constant_pool_fail(self):
        for instruction, size in (("L8UI", "s8"), ("L16UI", "s16"), ("L16SI", "s16")):
            with self.subTest(instruction=instruction):
                result = run(wrong_load(instruction, size) + CORRECT)
                self.assertEqual(result.returncode, 1, result.stdout)
                self.assertIn("Wrong literal load in byte_of_address:", result.stdout)
                self.assertIn(f"= {instruction} ", result.stdout)
                self.assertIn("1 wrong literal loads in 2 functions", result.stdout)

    def test_32_bit_literal_load_passes(self):
        result = run(CORRECT)
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual(
            result.stdout, "Literal loads: checked the machine code of 1 functions\n"
        )

    def test_diagnostic_is_printed(self):
        result = run(CORRECT + DIAGNOSTIC + CORRECT)
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual(
            result.stdout,
            DIAGNOSTIC + "Literal loads: checked the machine code of 2 functions\n",
        )

    def test_output_without_machine_code_fails(self):
        result = run(
            "   Compiling example v0.1.0\n"
            "    Finished `release` profile [optimized] target(s) in 1.00s\n"
        )
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("   Compiling example v0.1.0\n", result.stdout)
        self.assertIn("the build printed no machine code", result.stdout)


if __name__ == "__main__":
    unittest.main()
