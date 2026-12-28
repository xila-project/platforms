"""Tests of the board size report and of its budgets."""

import argparse
import contextlib
import io
import json
from pathlib import Path
import struct
import subprocess
import tempfile
import textwrap
import unittest
from unittest import mock

import feature_size
import size_report
from workflow_jobs import board_jobs, ci_jobs

ROOT = Path(__file__).resolve().parents[2]


def build_elf(sections, is_64_bit=False, machine=0):
    """Return a minimal little-endian ELF with the given (name, size) sections."""
    names = b"\0" + b"".join(name.encode() + b"\0" for name, _ in sections) + b".shstrtab\0"
    offsets, position = [], 1
    for name, _ in sections:
        offsets.append(position)
        position += len(name) + 1
    shstrtab_name = position
    header_size = 64 if is_64_bit else 52
    entry_size = 64 if is_64_bit else 40
    table = header_size + len(names)
    table += -table % 8
    entries = [(0, 0, 0)] + [(offset, 1, size) for offset, (_, size) in zip(offsets, sections)]
    entries.append((shstrtab_name, 3, len(names)))
    string_offset = header_size
    body = bytearray(table + entry_size * len(entries))
    body[string_offset:string_offset + len(names)] = names
    for index, (name, kind, size) in enumerate(entries):
        at = table + index * entry_size
        if is_64_bit:
            struct.pack_into("<IIQQQQIIQQ", body, at, name, kind, 0, 0, string_offset, size, 0, 0, 1, 0)
        else:
            struct.pack_into("<IIIIIIIIII", body, at, name, kind, 0, 0, string_offset, size, 0, 0, 1, 0)
    body[0:4] = b"\x7fELF"
    body[4] = 2 if is_64_bit else 1
    body[5] = 1
    struct.pack_into("<H", body, 0x12, machine)
    if is_64_bit:
        struct.pack_into("<Q", body, 0x28, table)
        struct.pack_into("<HHH", body, 0x3A, entry_size, len(entries), len(entries) - 1)
    else:
        struct.pack_into("<I", body, 0x20, table)
        struct.pack_into("<HHH", body, 0x2E, entry_size, len(entries), len(entries) - 1)
    return bytes(body)


class ElfSections(unittest.TestCase):
    sections = [
        (".vector_table", 400), (".text", 1000), (".rwtext", 24), (".rwtext.wifi", 6),
        (".rodata", 200), (".rodata_merge", 8), (".data", 30), (".data.wifi", 2),
        (".bss", 500), (".rwdata_dummy", 9999), (".rotext_dummy", 9999),
        (".debug_info", 9999),
    ]
    expected = {"text": 1030, "rodata": 208, "data": 32, "bss": 500, "ram_code": 0}

    def test_sums_the_sections_of_each_class(self):
        for is_64_bit in (False, True):
            with self.subTest(is_64_bit=is_64_bit), tempfile.TemporaryDirectory() as directory:
                path = Path(directory) / "firmware.elf"
                path.write_bytes(build_elf(self.sections, is_64_bit))
                self.assertEqual(size_report.elf_section_sizes(path), self.expected)

    def test_counts_riscv_trap_and_rwtext_as_ram_code(self):
        sections = [
            (".text", 100), (".trap", 20), (".rwtext", 30), (".rwtext.checked", 40),
            (".rodata", 50), (".data", 60), (".bss", 70),
        ]
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "riscv.elf"
            path.write_bytes(build_elf(sections, machine=243))
            self.assertEqual(size_report.elf_section_sizes(path), {
                "text": 100, "rodata": 50, "data": 60, "bss": 70, "ram_code": 90,
            })

    def test_feature_comparison_counts_retained_ram_separately(self):
        sections = [
            (".text", 100), (".rodata", 10), (".data", 20), (".bss", 30),
            (".rwtext", 40), (".rwdata_dummy", 40),
        ]
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "firmware.elf"
            path.write_bytes(build_elf(sections, machine=size_report.XTENSA))
            self.assertEqual(feature_size.sizes(path), (170, 90, 0))
            sections.append((".rtc_fast.persistent", 4))
            path.write_bytes(build_elf(sections, machine=size_report.XTENSA))
            self.assertEqual(feature_size.sizes(path), (170, 90, 4))

    def test_keeps_the_rwtext_classification_of_separate_xtensa_ram(self):
        sections = [
            (".text", 100), (".trap", 20), (".rwtext", 30), (".rwtext.checked", 40),
            (".rodata", 50), (".data", 60), (".bss", 70),
        ]
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "xtensa.elf"
            path.write_bytes(build_elf(sections, machine=94))
            self.assertEqual(size_report.elf_section_sizes(path), {
                "text": 170, "rodata": 50, "data": 60, "bss": 70, "ram_code": 0,
            })

    def test_counts_code_in_shared_xtensa_ram_as_ram_code(self):
        # The ESP32-S3 linker script reserves `.rwdata_dummy` for `.vectors`
        # and `.rwtext*`.
        sections = [
            (".vectors", 10), (".rwtext.checked", 40), (".rwtext", 30), (".rwtext.wifi", 20),
            (".rwdata_dummy", 100), (".rotext_dummy", 9999), (".text", 100), (".rodata", 50),
            (".data", 60), (".data.wifi", 5), (".bss", 70),
        ]
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "esp32s3.elf"
            path.write_bytes(build_elf(sections, machine=94))
            self.assertEqual(size_report.elf_section_sizes(path), {
                "text": 100, "rodata": 50, "data": 65, "bss": 70, "ram_code": 100,
            })

    def test_refuses_a_file_that_is_not_an_elf(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "firmware.bin"
            path.write_bytes(b"\0" * 128)
            with self.assertRaises(size_report.BudgetError):
                size_report.elf_section_sizes(path)

    def test_refuses_an_elf_without_code(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "firmware.elf"
            path.write_bytes(build_elf([(".bss", 10)]))
            with self.assertRaises(size_report.BudgetError):
                size_report.elf_section_sizes(path)


def build_symbol_elf(symbols, is_64_bit=False):
    """Return an ELF with `.text`, `.debug` and a symbol table.

    A symbol is its name, address, size, type and section: 1 for `.text`, 2 for `.debug`.
    """
    names = b"\0.text\0.debug\0"
    strings, table = bytearray(b"\0"), b""
    for name, address, size, kind, section in symbols:
        offset = len(strings)
        strings += name.encode() + b"\0"
        if is_64_bit:
            table += struct.pack("<IBBHQQ", offset, kind, 0, section, address, size)
        else:
            table += struct.pack("<IIIBBH", offset, address, size, kind, 0, section)
    header_size = 64 if is_64_bit else 52
    entry = "<IIQQQQIIQQ" if is_64_bit else "<IIIIIIIIII"
    names_at = header_size
    strings_at = names_at + len(names)
    table_at = strings_at + len(strings)
    sections_at = table_at + len(table)
    # The fields are the name, type, flags, address, offset, size, link, information,
    # alignment and entry size.
    sections = b"".join(struct.pack(entry, *fields) for fields in (
        (0, 0, 0, 0, 0, 0, 0, 0, 0, 0),
        (1, 1, 6, 0, 0, 100, 0, 0, 1, 0),
        (7, 1, 0, 0, 0, 100, 0, 0, 1, 0),
        (0, 2, 0, 0, table_at, len(table), 4, 0, 4, 0),
        (0, 3, 0, 0, strings_at, len(strings), 0, 0, 1, 0),
        (0, 3, 0, 0, names_at, len(names), 0, 0, 1, 0),
    ))
    header = bytearray(header_size)
    header[:6] = b"\x7fELF" + bytes((2 if is_64_bit else 1, 1))
    struct.pack_into("<Q" if is_64_bit else "<I", header, 0x28 if is_64_bit else 0x20, sections_at)
    struct.pack_into("<HHH", header, 0x3A if is_64_bit else 0x2E, struct.calcsize(entry), 6, 5)
    return bytes(header) + names + bytes(strings) + table + sections


class Symbols(unittest.TestCase):
    # `example::copy::<u8>`, `example::copy::<u16>`, `example::copy::<u32>` and `example::plain`.
    symbols = [
        ("_RINvCs1_7example4copyhEB2_", 0, 10, 2, 1),
        ("_RINvCs1_7example4copytEB2_", 16, 20, 2, 1),
        ("_RINvCs1_7example4copymEB2_", 16, 20, 2, 1),
        ("_RNvCs1_7example5plain", 48, 30, 2, 1),
        ("c_function", 80, 5, 2, 1),
        ("empty", 90, 0, 2, 1),
        ("debug", 0, 99, 1, 2),
        ("absolute", 0, 99, 0, 0xFFF1),
    ]

    def test_reads_the_symbols_in_memory_one_time_for_each_address(self):
        for is_64_bit in (False, True):
            with self.subTest(is_64_bit=is_64_bit), tempfile.TemporaryDirectory() as directory:
                path = Path(directory) / "firmware.elf"
                path.write_bytes(build_symbol_elf(self.symbols, is_64_bit))
                self.assertEqual(size_report.elf_symbols(path), [
                    ("_RINvCs1_7example4copyhEB2_", ".text", 10, 2),
                    ("_RINvCs1_7example4copymEB2_", ".text", 20, 2),
                    ("_RNvCs1_7example5plain", ".text", 30, 2),
                    ("c_function", ".text", 5, 2),
                ])

    def test_lists_the_largest_symbols_and_the_repeated_generic_functions(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "firmware.elf"
            path.write_bytes(build_symbol_elf(self.symbols))
            summary = size_report.symbol_summary(size_report.elf_symbols(path))
        self.assertEqual(summary, {
            "largest_symbols": [
                {"name": "example::plain", "section": ".text", "size": 30},
                {"name": "example::copy::<u32>", "section": ".text", "size": 20},
                {"name": "example::copy::<u8>", "section": ".text", "size": 10},
                {"name": "c_function", "section": ".text", "size": 5},
            ],
            "repeated_generic_function_count": 1,
            "repeated_generic_functions": [{"name": "example::copy", "copies": 2, "bytes": 30}],
        })

    def test_removes_only_generic_arguments(self):
        for name, expected in (
            ("example::plain", "example::plain"),
            ("example::copy::<u8, <A as B<C>>::D>", "example::copy"),
            ("<alloc::vec::Vec<u8>>::push", "<alloc::vec::Vec>::push"),
            ("<Device<Can> as Operations>::read::{closure#0}", "<Device as Operations>::read::{closure#0}"),
            ("run::{closure#0}<i32>", "run::{closure#0}"),
            ("call::<fn(u8) -> u16>::{closure#1}", "call::{closure#1}"),
            ("<fn(u8) -> Vec<u8> as Call>::call", "<fn(u8) -> Vec as Call>::call"),
            ("<[example::Item<u8>]>::to_vec_in::<Global>", "<[_]>::to_vec_in"),
        ):
            with self.subTest(name=name):
                self.assertEqual(size_report.without_generic_arguments(name), expected)

    def test_the_summary_has_a_size_limit(self):
        symbols = [
            (f"_RINvC1a{len(str(index)) + 401}{'f' * 401}{index}{kind}E", ".text", 4000 - index, 2)
            for index in range(1000) for kind in "ht"
        ]
        # Each pair of symbols is one function for `u8` and `u16`, with a long name.
        def demangle(names):
            return [f"{name[:-2]}::<{name[-2]}>" for name in names]

        with mock.patch.object(size_report, "demangle", demangle):
            summary = size_report.symbol_summary(symbols)
        self.assertEqual(len(summary["largest_symbols"]), 200)
        self.assertEqual(summary["repeated_generic_function_count"], 1000)
        self.assertLess(len(summary["repeated_generic_functions"]), 1000)
        self.assertGreater(len(summary["repeated_generic_functions"]), 0)
        self.assertLess(len(json.dumps(summary)), 100_000)


class Sizes(unittest.TestCase):
    def test_parses_sizes(self):
        self.assertEqual(size_report.parse_size("448 KiB"), 458752)
        self.assertEqual(size_report.parse_size("4 MiB"), 4194304)
        self.assertEqual(size_report.parse_size("0xBF0000"), 0xBF0000)
        self.assertEqual(size_report.parse_size(4096), 4096)
        with self.assertRaises(size_report.BudgetError):
            size_report.parse_size("4 MB")


class Report(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        patch = mock.patch.object(size_report, "ROOT", self.root)
        patch.start()
        self.addCleanup(patch.stop)
        (self.root / "layout.toml").write_text(textwrap.dedent("""
            [[partition]]
            name = "firmware"
            size = "64 KiB"
        """))
        (self.root / "firmware.elf").write_bytes(build_elf(ElfSections.sections))
        (self.root / "firmware.bin").write_bytes(b"\0" * 1500)
        self.budgets = self.root / "budgets.toml"

    def write_budgets(self, image=40000, static_ram=1000):
        self.budgets.write_text(textwrap.dedent(f"""
            [board.test]
            name = "Test board"
            elf = "firmware.elf"
            image = "firmware.bin"
            layout = "layout.toml"
            partition = "firmware"
            ram_bytes = 2048
            ram_source = "A test."
            flash_budget_bytes = {image}
            flash_reason = "A test."
            static_ram_budget_bytes = {static_ram}
            static_ram_reason = "A test."
        """))

    def arguments(self, base=None):
        return mock.Mock(board="test", budgets=self.budgets, base=base, output="out")

    def run_report(self, base=None):
        with contextlib.redirect_stdout(io.StringIO()) as output:
            status = size_report.run_report(self.arguments(base))
        return status, output.getvalue()

    def test_within_budget_exits_zero_and_writes_json(self):
        self.write_budgets()
        status, output = self.run_report()
        self.assertEqual(status, 0)
        report = json.loads((self.root / "out/test.json").read_text())
        self.assertEqual(report["image"], 1500)
        self.assertEqual(report["static_ram"], 532)
        self.assertEqual(report["partition"], 65536)
        self.assertEqual(report["ram"], 2048)
        self.assertEqual(report["largest_symbols"], [])
        self.assertIn("| test | Static RAM | 532 | - | - | 1000 | 2048 | 26.0 |", output)
        self.assertIn("| test | Image | 1500 | - | - | 40000 | 65536 | 2.3 |", output)

    def test_a_missing_demangler_does_not_fail_the_report(self):
        self.write_budgets()
        with mock.patch.object(size_report.shutil, "which", return_value=None), \
                contextlib.redirect_stderr(io.StringIO()) as errors:
            self.assertEqual(self.run_report()[0], 0)
        self.assertIn("c++filt", errors.getvalue())
        self.assertNotIn("largest_symbols", json.loads((self.root / "out/test.json").read_text()))

    def test_exceeded_image_budget_fails(self):
        self.write_budgets(image=1499)
        self.assertEqual(self.run_report()[0], 1)

    def test_exceeded_static_ram_budget_fails(self):
        self.write_budgets(static_ram=531)
        self.assertEqual(self.run_report()[0], 1)

    def test_budget_equal_to_the_measurement_passes(self):
        self.write_budgets(image=1500, static_ram=532)
        self.assertEqual(self.run_report()[0], 0)

    def test_prints_the_change_against_the_base_report(self):
        self.write_budgets()
        base = self.root / "base"
        base.mkdir()
        (base / "test.json").write_text(json.dumps({
            "version": 1, "image": 1400, "text": 1030, "rodata": 208, "data": 40, "bss": 400,
            "static_ram": 440,
        }))
        status, output = self.run_report(base)
        self.assertEqual(status, 0)
        self.assertIn("| test | Image | 1500 | 1400 | +100 |", output)
        self.assertIn("| test | .data | 32 | 40 | -8 |", output)
        self.assertIn("| test | Static RAM | 532 | 440 | +92 |", output)

    def test_ignores_a_base_report_of_another_version(self):
        self.write_budgets()
        base = self.root / "base"
        base.mkdir()
        (base / "test.json").write_text(json.dumps({"version": 0, "image": 1}))
        self.assertNotIn("| 1 |", self.run_report(base)[1])

    def test_a_missing_image_is_an_error(self):
        self.write_budgets()
        (self.root / "firmware.bin").unlink()
        with self.assertRaises(size_report.BudgetError):
            self.run_report()

    def test_an_elf_without_static_data_is_an_error(self):
        self.write_budgets()
        (self.root / "firmware.elf").write_bytes(build_elf([(".text", 1000), (".rodata", 200)]))
        with self.assertRaisesRegex(size_report.BudgetError, "static RAM is wrong"):
            self.run_report()

    def test_an_elf_without_ram_code_is_an_error_only_with_shared_ram(self):
        self.write_budgets()
        code = [(".text", 100), (".rwtext", 40), (".data", 60), (".bss", 70)]
        elf = self.root / "firmware.elf"
        elf.write_bytes(build_elf(code, machine=size_report.XTENSA))
        self.assertEqual(self.run_report()[0], 0)
        with self.budgets.open("a") as budgets:
            budgets.write("code_in_data_ram = true\n")
        with self.assertRaisesRegex(size_report.BudgetError, "no code in the data RAM"):
            self.run_report()
        elf.write_bytes(build_elf([*code, (".rwdata_dummy", 40)], machine=size_report.XTENSA))
        self.assertEqual(self.run_report()[0], 0)

    def test_a_flash_budget_larger_than_the_partition_is_refused(self):
        self.write_budgets(image=65537)
        with self.assertRaises(size_report.BudgetError):
            size_report.load_budgets(self.budgets)

    def test_a_static_ram_budget_larger_than_the_board_ram_is_refused(self):
        self.write_budgets(static_ram=2049)
        with self.assertRaises(size_report.BudgetError):
            size_report.load_budgets(self.budgets)

    def test_reads_the_application_size_from_an_espflash_log(self):
        (self.root / "save.log").write_text("App/part. size: 599,216/3,145,728 bytes, 19.05%\n")
        board = {"name": "Test", "image_log": "save.log"}
        self.assertEqual(size_report.image_size(board), 599216)

    def test_reads_a_partition_table(self):
        (self.root / "partitions.csv").write_text(textwrap.dedent("""
            # Name, Type, SubType, Offset, Size, Flags
            factory, app, factory, 0x10000, 0x300000,
            storage, data, littlefs, 0x310000, 0xCF0000,
        """))
        board = {"name": "Test", "partition_table": "partitions.csv", "partition": "factory"}
        self.assertEqual(size_report.partition_capacity(board), 0x300000)


class BaseReport(unittest.TestCase):
    def test_the_base_report_comes_from_the_newest_commit_of_main(self):
        def gh(command, **_):
            output = ""
            if "artifacts" in command[2]:
                # The first line is a pull request. The queue tested `b`, then `a`.
                output = "request 9\na 3\nb 2\nb 1\n"
            elif "commits" in command[2]:
                output = "untested\nb\na\n"
            else:
                downloads.append(command[3])
                directory = Path(command[command.index("--dir") + 1])
                (directory / "my-board.json").write_text("{}")
            return subprocess.CompletedProcess(command, 0, output, "")

        downloads = []
        with tempfile.TemporaryDirectory() as directory, \
                mock.patch.dict("os.environ", {"GITHUB_REPOSITORY": "xila-project/platforms"}), \
                mock.patch.object(size_report.subprocess, "run", gh), \
                contextlib.redirect_stdout(io.StringIO()):
            arguments = argparse.Namespace(board="my-board", directory=directory)
            self.assertEqual(size_report.run_fetch_base(arguments), 0)
        self.assertEqual(downloads, ["2"])


class RepositoryBudgets(unittest.TestCase):
    def setUp(self):
        self.boards = size_report.load_budgets()

    def test_every_budget_is_valid_against_the_committed_layouts(self):
        # load_budgets checks the reasons, the key set and both capacities.
        self.assertTrue(self.boards)

    def test_every_esp32_s3_board_has_code_in_the_data_ram(self):
        manifests = (ROOT / "examples/boards").glob("*/Cargo.toml")
        esp32_s3 = {path.parent.name for path in manifests if '"esp32s3"' in path.read_text()}
        self.assertEqual(
            {name for name, board in self.boards.items() if board.get("code_in_data_ram") is True},
            esp32_s3 & self.boards.keys(),
        )

    def test_the_budgets_cover_the_boards_that_ci_reports(self):
        reported = [job["BOARD"] for job in board_jobs().values() if job.get("SIZE_REPORT")]
        reported += ["nano-33-ble", "raspberry-pi-pico-2-w", "stm32f746g-discovery"]
        self.assertCountEqual(self.boards, reported)

    def test_the_ci_jobs_report_before_they_end(self):
        jobs = ci_jobs()
        for name in ("nano-33-ble", "raspberry-pi-pico-2-w", "stm32f746g-discovery", *board_jobs()):
            job = jobs[name]
            self.assertEqual(job["permissions"], {"contents": "read", "actions": "read"})
            commands = [step["run"] for step in job["steps"] if "run" in step]
            self.assertTrue(any(command.startswith("mise run ci:size-base ") for command in commands))
            self.assertTrue(any(command.startswith("mise run ci:size-report ") for command in commands))


if __name__ == "__main__":
    unittest.main()
