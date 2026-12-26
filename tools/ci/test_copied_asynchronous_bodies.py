"""Tests of the list of asynchronous bodies that an image holds more than once."""

import contextlib
import io
import os
from pathlib import Path
import struct
import tempfile
import unittest
from unittest import mock

import copied_asynchronous_bodies
from size_report import load_budgets
from workflow_jobs import board_jobs, ci_jobs

# Abbreviation codes of the fixture.
UNIT, NAMESPACE, ABSTRACT, FUNCTION, COPY, INLINED, VARIABLE, INLINED_RANGES = range(1, 9)
CODE = 0x1000
RUST, C = 0x1C, 0x0C


def abbreviations():
    entries = {
        UNIT: (0x11, True, [(0x13, 0x05), (0x11, 0x01)]),
        NAMESPACE: (0x39, True, [(0x03, 0x08)]),
        # The name is in the string table.
        ABSTRACT: (0x2E, False, [(0x03, 0x0E)]),
        FUNCTION: (0x2E, True, [(0x03, 0x08), (0x11, 0x01), (0x12, 0x06)]),
        COPY: (0x2E, True, [(0x31, 0x13), (0x11, 0x01), (0x12, 0x06)]),
        INLINED: (0x1D, False, [(0x31, 0x13), (0x11, 0x01), (0x12, 0x06)]),
        # A location expression: the reader must skip an entry of variable size.
        VARIABLE: (0x34, False, [(0x02, 0x18), (0x3B, 0x0F)]),
        INLINED_RANGES: (0x1D, False, [(0x31, 0x13), (0x55, 0x17)]),
    }
    data = b""
    for code, (tag, children, attributes) in entries.items():
        data += bytes([code, tag, children])
        data += b"".join(bytes(pair) for pair in attributes) + b"\0\0"
    return data + b"\0"


class Unit:
    """Write the debug information of one compile unit."""

    def __init__(self, language=RUST):
        self.body, self.strings = b"", b"\0"
        self.add(UNIT, struct.pack("<HI", language, 0))

    def add(self, code, content=b""):
        position = 11 + len(self.body)
        self.body += bytes([code]) + content
        return position

    def end(self):
        self.body += b"\0"

    def body_of(self, *path):
        """Declare the function at `path`. Return its position."""
        for name in path[:-1]:
            self.add(NAMESPACE, name.encode() + b"\0")
        position = self.add(ABSTRACT, struct.pack("<I", len(self.strings)))
        self.strings += path[-1].encode() + b"\0"
        for _ in path[:-1]:
            self.end()
        return position

    def function(self, name, start, size):
        """Start a function with code. Close it with `end`."""
        self.add(FUNCTION, name.encode() + b"\0" + struct.pack("<II", start, size))

    def copy(self, origin, start, size):
        """Start a separate function with the code of `origin`. Close it with `end`."""
        self.add(COPY, struct.pack("<III", origin, start, size))

    def inlined(self, origin, start, size):
        self.add(INLINED, struct.pack("<III", origin, start, size))

    def sections(self):
        content = struct.pack("<HIB", 4, 0, 4) + self.body + b"\0"
        return {
            ".debug_info": struct.pack("<I", len(content)) + content,
            ".debug_abbrev": abbreviations(),
            ".debug_str": self.strings,
        }


def elf(sections, code_size):
    """Return a 32-bit ELF file with `sections` and one executable section."""
    names, content, headers = b"\0", b"\0" * 52, [bytes(40)]
    for name, data, kind, flags, address in [
        (".text", bytes(code_size), 1, 6, CODE),
        *((name, data, 1, 0, 0) for name, data in sections.items()),
        (".shstrtab", b"", 3, 0, 0),
    ]:
        label = len(names)
        names += name.encode() + b"\0"
        if name == ".shstrtab":
            data = names
        headers.append(struct.pack(
            "<10I", label, kind, flags, address, len(content), len(data), 0, 0, 1, 0
        ))
        content += data
    header = b"\x7fELF" + bytes([1, 1, 1]) + bytes(9)
    header += struct.pack(
        "<HHIIIIIHHHHHH", 2, 40, 1, CODE, 0, len(content), 0, 52, 0, 0, 40, len(headers),
        len(headers) - 1,
    )
    return header + content[52:] + b"".join(headers)


def rows(unit, extra=None):
    sections = {**unit.sections(), **(extra or {})}
    return copied_asynchronous_bodies.copied_bodies(sections, [(CODE, CODE + 0x1000)])


class CopiedBodies(unittest.TestCase):
    def test_counts_inlined_and_separate_copies(self):
        unit = Unit()
        read = unit.body_of("file", "read", "{async_fn#0}")
        unit.copy(read, CODE, 100)
        unit.end()
        unit.function("caller", CODE + 0x100, 0x80)
        unit.add(VARIABLE, b"\x03\x91\x80\x01\x85\x01")
        unit.inlined(read, CODE + 0x110, 40)
        unit.inlined(read, CODE + 0x140, 60)
        unit.end()
        self.assertEqual(rows(unit), ([(100, 3, 200, "file::read::{async_fn#0}")], 100))

    def test_ignores_one_copy_other_functions_and_removed_code(self):
        unit = Unit()
        single = unit.body_of("single", "{async_fn#0}")
        plain = unit.body_of("plain")
        closure = unit.body_of("read", "{async_fn#0}", "{closure#1}")
        unit.function("caller", CODE, 0x200)
        unit.inlined(single, CODE, 40)
        # The linker removed this copy: its address is 0.
        unit.inlined(single, 0, 40)
        # The linker merged this copy with the first one.
        unit.inlined(single, CODE, 40)
        for origin in (plain, closure):
            unit.inlined(origin, CODE + 0x40, 40)
            unit.inlined(origin, CODE + 0x80, 40)
        unit.end()
        self.assertEqual(rows(unit), ([], 0))

    def test_counts_nested_bytes_one_time_in_the_total(self):
        unit = Unit()
        outer = unit.body_of("outer", "{async_fn#0}")
        inner = unit.body_of("inner", "{async_block#0}<u8>")
        unit.function("caller", CODE, 0x200)
        for start in (CODE, CODE + 0x100):
            unit.inlined(outer, start, 100)
            unit.inlined(inner, start + 20, 30)
        unit.end()
        self.assertEqual(rows(unit), (
            [(100, 2, 200, "outer::{async_fn#0}"), (30, 2, 60, "inner::{async_block#0}<u8>")],
            100,
        ))

    def test_reads_split_ranges(self):
        unit = Unit()
        body = unit.body_of("wait", "{async_fn#0}")
        unit.function("caller", CODE, 0x200)
        unit.add(INLINED_RANGES, struct.pack("<II", body, 0))
        unit.inlined(body, CODE + 0x100, 50)
        unit.end()
        ranges = struct.pack("<8I", CODE, CODE + 10, 0xFFFFFFFF, CODE, 32, 52, 0, 0)
        self.assertEqual(rows(unit, {".debug_ranges": ranges}), ([(30, 2, 80, "wait::{async_fn#0}")], 30))

    def test_reads_only_the_units_of_rust(self):
        unit = Unit()
        body = unit.body_of("wait", "{async_fn#0}")
        unit.function("caller", CODE, 0x200)
        unit.inlined(body, CODE, 90)
        unit.inlined(body, CODE + 0x100, 80)
        unit.end()
        # A unit of C with an unknown abbreviation, and one with DWARF version 5.
        other = Unit(C)
        other.add(100)
        information = other.sections()[".debug_info"] + struct.pack("<IHI", 6, 5, 0)
        information += unit.sections()[".debug_info"]
        self.assertEqual(
            rows(unit, {".debug_info": information}), ([(80, 2, 170, "wait::{async_fn#0}")], 80)
        )


class Command(unittest.TestCase):
    def run_command(self, content):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "firmware.elf"
            path.write_bytes(content)
            summary = Path(directory) / "summary.md"
            summary.touch()
            output = io.StringIO()
            with contextlib.redirect_stdout(output), contextlib.redirect_stderr(output), \
                    mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": str(summary)}):
                code = copied_asynchronous_bodies.main(["nano-33-ble", "--elf", str(path)])
            self.summary = summary.read_text(encoding="utf-8")
        return code, output.getvalue()

    def image(self):
        unit = Unit()
        body = unit.body_of("wait", "{async_fn#0}")
        unit.function("caller", CODE, 0x200)
        unit.inlined(body, CODE, 90)
        unit.inlined(body, CODE + 0x100, 80)
        unit.end()
        return elf(unit.sections(), 0x200)

    def test_prints_the_list_and_adds_it_to_the_summary(self):
        code, output = self.run_command(self.image())
        self.assertEqual(code, 0)
        self.assertIn("       80       2       170  wait::{async_fn#0}", output)
        self.assertIn("Bodies with more than one copy: 1. Avoidable code: 80 bytes.", output)
        self.assertEqual(
            self.summary,
            "## Asynchronous bodies with more than one copy: Arduino Nano 33 BLE\n\n"
            f"```text\n{output}```\n\n",
        )

    def test_an_image_that_it_cannot_read_fails(self):
        unit = Unit()
        unit.function("caller", CODE, 0x200)
        unit.end()
        damaged = Unit().sections() | {".debug_abbrev": b""}
        cut = self.image()[:-20]
        for content in (b"text", elf({}, 4), elf(unit.sections(), 0x200), elf(damaged, 4), cut):
            code, output = self.run_command(content)
            self.assertEqual(code, 1)
            self.assertIn("Error:", output)
            self.assertEqual(self.summary, "")


class Workflow(unittest.TestCase):
    def test_each_job_lists_the_bodies_after_its_size_report(self):
        jobs = ci_jobs()
        for name in {*load_budgets(), *board_jobs()} & set(jobs):
            names = [step.get("name", "") for step in jobs[name]["steps"]]
            uploads = [index for index, step in enumerate(names) if step == "Report | Upload size report"]
            lists = [
                index for index, step in enumerate(jobs[name]["steps"])
                if "ci:copied-asynchronous-bodies" in step.get("run", "")
            ]
            # A list that fails must not stop the size budgets. A later build replaces the ELF file.
            self.assertEqual(lists, [index + 1 for index in uploads], name)
            self.assertTrue(lists, name)


if __name__ == "__main__":
    unittest.main()
