"""Tests of the stack frame check of the WT32 board firmware."""

import contextlib
import io
from pathlib import Path
import tempfile
import textwrap
import unittest
from unittest import mock

import yaml

import stack_frames

ROOT = Path(__file__).resolve().parents[2]


def disassembly(*functions):
    """Return `objdump -d --no-show-raw-insn` lines for (name, instructions) pairs."""
    lines = ["", "firmware.elf:     file format elf32-xtensa-le", ""]
    address = 0x42000000
    for name, instructions in functions:
        lines.append(f"{address:08x} <{name}>:")
        for instruction in instructions:
            mnemonic, _, operands = instruction.partition(" ")
            lines.append(f"{address:8x}:\t{mnemonic}\t{operands}")
            address += 3
        lines.append("")
    return lines


def parse(*instructions):
    """Return `(frames, dynamic, skipped)` for one function."""
    return stack_frames.parse_frames(disassembly(("function", instructions)))


def frames(*instructions):
    """Return the frame size that the parser reads for one function."""
    parsed, _, _ = parse(*instructions)
    return parsed[0][0] if parsed else None


class Prologue(unittest.TestCase):
    """The instruction sequences are the ones that the Espressif compilers emit."""

    def test_entry_holds_small_frames(self):
        self.assertEqual(frames("entry a1, 32", "retw.n"), 32)
        # `objdump` prints a large immediate in hexadecimal.
        self.assertEqual(frames("entry a1, 0x7d30", "retw.n"), 32048)

    def test_rust_large_frame_from_a_literal(self):
        self.assertEqual(frames(
            "entry a1, 32",
            "l32r a8, 4000d4 <args-0x2774> (a150 <args-0x3f86f8>)",
            "sub a8, a1, a8",
            "movsp a1, a8",
        ), 32 + 0xA150)

    def test_rust_large_frame_from_immediates(self):
        self.assertEqual(frames(
            "entry a1, 32",
            "movi a8, 224",
            "addmi a8, a8, 0x7f00",
            "sub a8, a1, a8",
            "movsp a1, a8",
        ), 32 + 32736)

    def test_c_large_frame_from_stack_pointer_immediates(self):
        self.assertEqual(frames(
            "entry a1, 32",
            "addmi a8, a1, 0xffff8000",
            "addmi a8, a8, 0xffffe000",
            "addi a8, a8, 16",
            "movsp a1, a8",
        ), 32 + 40960 - 16)

    def test_c_large_frame_from_a_shifted_constant(self):
        self.assertEqual(frames(
            "entry a1, 32",
            "movi a8, 0xfffffd7b",
            "slli a8, a8, 6",
            "add.n a8, a1, a8",
            "movsp a1, a8",
        ), 32 + 645 * 64)

    def test_c_large_frame_from_a_negative_literal(self):
        self.assertEqual(frames(
            "entry a1, 32",
            "l32r a8, 40370000 <_literal> (fffb6c20 <_end+0x1>)",
            "add.n a8, a1, a8",
            "movsp a1, a8",
        ), 32 + 300000)

    def test_stores_do_not_change_their_first_operand(self):
        self.assertEqual(frames(
            "entry a1, 32",
            "movi.n a8, 100",
            "s32i.n a8, a1, 0",
            "sub a8, a1, a8",
            "movsp a1, a8",
        ), 132)

    def test_alloca_after_a_branch_is_not_the_frame(self):
        parsed, dynamic, _ = parse(
            "entry a1, 48",
            "beqz a2, 42000010 <function+0x10>",
            "sub a3, a1, a2",
            "movsp a1, a3",
        )
        self.assertEqual([size for size, _, _ in parsed], [48])
        self.assertEqual(dynamic, [])

    def test_alloca_in_the_prologue_keeps_the_entry_frame(self):
        # A variable length array before any branch or call, as GCC compiles
        # `soc_get_available_memory_regions` of ESP-IDF 5.3.2.
        parsed, dynamic, _ = parse(
            "entry a1, 48",
            "l32r a3, 400d0020 <_stext> (3ffb0000 <_data_start>)",
            "l32i.n a5, a3, 0",
            "slli a3, a5, 4",
            "srli a3, a3, 4",
            "sub a3, a1, a3",
            "movsp a1, a3",
        )
        self.assertEqual([size for size, _, _ in parsed], [48])
        self.assertEqual(dynamic, parsed)

    def test_only_functions_that_start_with_entry_have_a_frame(self):
        parsed, dynamic, skipped = stack_frames.parse_frames(disassembly(
            ("handler", ["wsr.excsave1 a0", "entry a1, 64"]),
            ("literal_pool", [".byte 36"]),
            ("empty", []),
            ("first", ["entry a1, 16", "retw.n"]),
            ("second", ["entry a1, 32", "retw.n"]),
        ))
        self.assertEqual([(size, name) for size, _, name in parsed], [(16, "first"), (32, "second")])
        self.assertEqual((dynamic, skipped), ([], 3))


class MainStack(unittest.TestCase):
    def test_size_comes_from_the_linker_symbols(self):
        symbols = "3fccf068 A _stack_end\n3fccf068 A _stack_end_cpu0\n3fcdb700 A _stack_start\n"
        self.assertEqual(stack_frames.main_stack_size(symbols), 0x3FCDB700 - 0x3FCCF068)

    def test_missing_symbols_fail(self):
        with self.assertRaisesRegex(stack_frames.StackError, "_stack_start"):
            stack_frames.main_stack_size("3fcdb700 A _stack_start\n")


class Report(unittest.TestCase):
    stack = 40_000  # The limit is 10,000 bytes.
    names = {
        "a": "firmware::start::{closure#0}",
        "b": "drivers::speaker::new_system",
        "c": "shell::main",
    }

    def allow(self, **changes):
        return {
            "boards": ["wt32-sc01"], "function": "speaker::new_system",
            "maximum_bytes": 20_000, "issue": "https://example.org/1", "reason": "test",
        } | changes

    def check(self, frames, allowed=(), dynamic=()):
        lines, failed = stack_frames.check(
            frames, list(dynamic), self.names, self.stack, list(allowed))
        return "\n".join(lines), failed

    def test_frames_within_the_limit_pass_and_show_the_largest(self):
        text, failed = self.check([(10_000, 1, "a")])
        self.assertFalse(failed)
        self.assertIn("10,000  ok", text)

    def test_dynamic_frame_is_listed_and_does_not_fail(self):
        text, failed = self.check([(48, 1, "c")], dynamic=[(48, 1, "c")])
        self.assertFalse(failed)
        self.assertIn("Dynamic frame, not checked: shell::main", text)

    def test_large_frame_fails_with_its_name_and_the_remedy(self):
        text, failed = self.check([(10_016, 1, "a"), (16, 2, "c")])
        self.assertTrue(failed)
        self.assertIn("TOO LARGE     firmware::start::{closure#0}", text)
        self.assertIn("tools/ci/stack_frames.toml", text)

    def test_allowed_frame_passes_until_it_grows(self):
        text, failed = self.check([(20_000, 1, "b")], [self.allow()])
        self.assertFalse(failed)
        self.assertIn("allowed", text)
        text, failed = self.check([(20_016, 1, "b")], [self.allow()])
        self.assertTrue(failed)
        self.assertIn("GREW", text)

    def test_unused_entry_prints_a_note(self):
        text, failed = self.check([(32, 1, "c")], [self.allow()])
        self.assertFalse(failed)
        self.assertIn("Remove this entry", text)

    def test_allow_list_entries_are_complete_and_filtered_by_board(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "stack_frames.toml"
            path.write_text(textwrap.dedent("""
                [[allow]]
                boards = ["wt32-sc01"]
                function = "shell::main"
                maximum_bytes = 12000
                issue = "https://example.org/1"
                reason = "test"
            """))
            self.assertEqual(len(stack_frames.load_allow_list(path, "wt32-sc01")), 1)
            self.assertEqual(stack_frames.load_allow_list(path, "wt32-sc01-plus"), [])
            path.write_text('[[allow]]\nboards = ["wt32-sc01"]\nfunction = "x"\n')
            with self.assertRaisesRegex(stack_frames.StackError, "maximum_bytes, issue, reason"):
                stack_frames.load_allow_list(path, "wt32-sc01")


class Command(unittest.TestCase):
    def run_check(self, frame):
        outputs = {
            "nm": "3fc00000 A _stack_end\n3fc0a000 A _stack_start\n",  # 40,960 bytes.
            "objdump": "\n".join(disassembly(
                ("large", [f"entry a1, {frame}"]),
                ("vector", ["rfe"]),
            )),
            "c++filt": "firmware::large\n",
        }
        text = io.StringIO()
        with tempfile.NamedTemporaryFile() as elf, \
                mock.patch.object(stack_frames, "toolchain_binaries", return_value=""), \
                mock.patch.object(stack_frames, "output",
                                  side_effect=lambda *command, **_: outputs[command[0]]), \
                contextlib.redirect_stdout(text):
            status = stack_frames.main(["--gcc-version", "1", "wt32-sc01", "--elf", elf.name])
        return status, text.getvalue()

    def test_exit_status_follows_the_limit(self):
        status, text = self.run_check(10240)
        self.assertEqual(status, 0, text)
        self.assertIn("1 functions read, 1 symbols without `entry` skipped", text)
        status, text = self.run_check(10256)
        self.assertEqual(status, 1)
        self.assertIn("firmware::large", text)


class Policy(unittest.TestCase):
    def test_committed_allow_list_is_complete(self):
        for board in stack_frames.BOARDS:
            for entry in stack_frames.load_allow_list(stack_frames.ALLOW_LIST, board):
                self.assertRegex(entry["issue"], r"^https://github\.com/xila-project/\w+/issues/\d+$")

    def test_ci_checks_the_default_build_of_every_board(self):
        workflow = yaml.safe_load((ROOT / ".github/workflows/ci.yml").read_text())
        job = workflow["jobs"]["espressif-boards"]
        rows = [row for row in job["strategy"]["matrix"]["include"] if row.get("stack-frames")]
        # A row with `stack-frames-elf` checks another build of the board. It
        # does not replace the check of the default build.
        checked = {row["board"]: row["task"] for row in rows if "stack-frames-elf" not in row}
        self.assertEqual(checked, {board: f"release:{board}" for board in stack_frames.BOARDS})
        # The release build of the WT32-SC01 Plus has no publisher key, so no
        # HTTPS client. Only the literal load check builds the client.
        others = [
            (row["board"], row["task"], row["stack-frames-elf"])
            for row in rows if "stack-frames-elf" in row
        ]
        self.assertEqual(others, [(
            "wt32-sc01-plus",
            "check:wt32-sc01-plus-literal-loads",
            "target/espressif-emulator/wt32-sc01-plus-literal-loads.elf",
        )])
        steps = [step for step in job["steps"] if "ci:stack-frames" in step.get("run", "")]
        self.assertEqual([step["if"] for step in steps], ["matrix.stack-frames"])


if __name__ == "__main__":
    unittest.main()
