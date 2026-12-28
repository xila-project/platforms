import argparse
import contextlib
import io
import os
import struct
import unittest
from unittest import mock

import espressif_layout_check
from espressif_layout_check import (
    ACCEPT_VARIABLE,
    BLANK,
    DEFAULT_TABLE_OFFSET,
    DIFFERENT,
    SAME,
    STORAGE_KEPT,
    TABLE_LENGTH,
    compare,
    parse_region,
    refusal,
    storage_entry,
)

OFFSET = 0x10000
ERASED = b"\xff" * TABLE_LENGTH


def table(*entries):
    """A made-up partition table with one 32-byte entry for each byte value."""
    return b"".join(bytes([0xAA, 0x50, value]) + bytes(29) for value in entries)


def entry(label, offset, size, subtype=0x83, flags=0):
    """One data partition table entry with a label."""
    return struct.pack("<2sBBII16sI", b"\xaa\x50", 1, subtype, offset, size, label, flags)


def board(**regions):
    """A board read function: erased flash, except the given regions.

    Keys are `at_<hexadecimal offset>`; the function records each read.
    """
    contents = {int(key[3:], 16): value for key, value in regions.items()}
    reads = []

    def read(offset):
        reads.append(offset)
        return contents.get(offset, ERASED)

    read.reads = reads
    return read


class CompareTest(unittest.TestCase):
    def test_equal_tables_are_the_same(self):
        generated = table(1, 2).ljust(TABLE_LENGTH, b"\xff")
        read = board(at_10000=generated)
        self.assertEqual(compare(read, OFFSET, generated), (SAME, OFFSET))
        self.assertEqual(read.reads, [OFFSET])

    def test_a_short_generated_table_is_padded_with_erased_bytes(self):
        read = board(at_10000=table(1, 2).ljust(TABLE_LENGTH, b"\xff"))
        self.assertEqual(compare(read, OFFSET, table(1, 2)), (SAME, OFFSET))

    def test_an_erased_board_has_no_table(self):
        read = board()
        self.assertEqual(compare(read, OFFSET, table(1)), (BLANK, OFFSET))
        self.assertEqual(read.reads, [OFFSET, DEFAULT_TABLE_OFFSET])

    def test_a_table_at_the_default_offset_is_another_layout(self):
        read = board(at_8000=table(1).ljust(TABLE_LENGTH, b"\xff"))
        self.assertEqual(
            compare(read, OFFSET, table(1)), (DIFFERENT, DEFAULT_TABLE_OFFSET),
        )

    def test_other_bytes_at_the_default_offset_are_not_a_table(self):
        read = board(at_8000=b"\x00" * TABLE_LENGTH)
        self.assertEqual(compare(read, OFFSET, table(1)), (BLANK, OFFSET))

    def test_a_layout_at_the_default_offset_reads_once(self):
        read = board()
        self.assertEqual(
            compare(read, DEFAULT_TABLE_OFFSET, table(1)),
            (BLANK, DEFAULT_TABLE_OFFSET),
        )
        self.assertEqual(read.reads, [DEFAULT_TABLE_OFFSET])

    def test_another_table_differs(self):
        read = board(at_10000=table(1, 3).ljust(TABLE_LENGTH, b"\xff"))
        self.assertEqual(compare(read, OFFSET, table(1, 2)), (DIFFERENT, OFFSET))

    def test_another_table_with_the_same_storage_keeps_the_storage(self):
        storage = entry(b"storage", 0xC20000, 0x3E0000)
        present = entry(b"firmware-b", 0x620000, 0x600000) + storage
        layout = entry(b"firmware-b", 0x5A0000, 0x580000) + storage
        read = board(at_10000=present.ljust(TABLE_LENGTH, b"\xff"))
        self.assertEqual(compare(read, OFFSET, layout), (STORAGE_KEPT, OFFSET))

    def test_a_storage_with_another_offset_or_size_differs(self):
        layout = entry(b"storage", 0xC20000, 0x3E0000)
        for region in [(0x410000, 0x3E0000), (0xC20000, 0x2E0000)]:
            present = entry(b"storage", *region).ljust(TABLE_LENGTH, b"\xff")
            self.assertEqual(
                compare(board(at_10000=present), OFFSET, layout), (DIFFERENT, OFFSET),
            )

    def test_a_storage_with_another_type_or_flags_differs(self):
        layout = entry(b"storage", 0xC20000, 0x3E0000)
        for change in [{"subtype": 0x81}, {"flags": 1}]:
            present = entry(b"storage", 0xC20000, 0x3E0000, **change)
            read = board(at_10000=present.ljust(TABLE_LENGTH, b"\xff"))
            self.assertEqual(compare(read, OFFSET, layout), (DIFFERENT, OFFSET))

    def test_a_partly_written_table_differs(self):
        storage = entry(b"storage", 0xC20000, 0x3E0000)
        layout = entry(b"firmware-a", 0x20000, 0x580000) + storage
        read = board(at_10000=layout[:-32].ljust(TABLE_LENGTH, b"\xff"))
        self.assertEqual(compare(read, OFFSET, layout), (DIFFERENT, OFFSET))

    def test_a_table_without_storage_has_no_entry(self):
        self.assertIsNone(storage_entry(entry(b"firmware", 0x20000, 0x1000)))
        self.assertIsNone(storage_entry(ERASED))

    def test_a_change_after_the_entries_differs(self):
        changed = bytearray(table(1).ljust(TABLE_LENGTH, b"\xff"))
        changed[TABLE_LENGTH - 1] = 0
        read = board(at_10000=bytes(changed))
        self.assertEqual(compare(read, OFFSET, table(1)), (DIFFERENT, OFFSET))

    def test_an_empty_or_short_read_is_an_error(self):
        for data in [b"", b"\xff" * (TABLE_LENGTH - 1), ERASED + b"\xff"]:
            with self.assertRaises(ValueError):
                compare(board(at_10000=data), OFFSET, table(1))
        with self.assertRaises(ValueError):
            compare(board(at_8000=b"\xaa\x50"), OFFSET, table(1))


class RegionTest(unittest.TestCase):
    def test_parses_hexadecimal_values(self):
        self.assertEqual(parse_region("0x410000:0xBF0000"), (0x410000, 0xBF0000))

    def test_refuses_a_value_without_size(self):
        with self.assertRaises(argparse.ArgumentTypeError):
            parse_region("0x410000")


class RefusalTest(unittest.TestCase):
    def test_names_the_backup_command_and_the_full_installation(self):
        arguments = argparse.Namespace(
            chip="esp32s3",
            layout="layout.toml",
            previous_storage=(0x410000, 0xBF0000),
        )
        message = refusal(arguments, 0x10000)
        self.assertIn("0x10000", message)
        self.assertIn("read-flash --after no-reset", message)
        self.assertIn("--chip esp32s3", message)
        self.assertIn("0x410000 0xbf0000 storage-backup.bin", message)
        self.assertIn("full installation", message)
        self.assertIn("stopped before its end", message)
        self.assertIn("XILA_ACCEPT_LAYOUT_CHANGE=1", message)


class MainTest(unittest.TestCase):
    """The exit code decides if the flash task continues and writes the board."""

    STORAGE = entry(b"storage", 0xC20000, 0x3E0000)
    LAYOUT = entry(b"firmware-b", 0x5A0000, 0x580000) + STORAGE

    def run_main(self, present, accept=None):
        """Run the tool on a board with this table: the exit code and the output."""
        read = board(at_10000=present.ljust(TABLE_LENGTH, b"\xff"))
        arguments = ["espressif_layout_check.py", "--espflash", "espflash", "--chip", "esp32s3",
                     "--port", "port", "--layout", "layout.toml"]
        output, errors = io.StringIO(), io.StringIO()
        with (
            mock.patch("sys.argv", arguments),
            mock.patch.dict(os.environ),
            mock.patch.multiple(
                espressif_layout_check,
                table_offset=lambda layout: OFFSET,
                generated_table=lambda layout, directory: self.LAYOUT,
                board_table=lambda arguments, offset, directory: read(offset),
            ),
            contextlib.redirect_stdout(output),
            contextlib.redirect_stderr(errors),
        ):
            os.environ.pop(ACCEPT_VARIABLE, None)
            if accept is not None:
                os.environ[ACCEPT_VARIABLE] = accept
            return espressif_layout_check.main(), output.getvalue(), errors.getvalue()

    def test_the_same_table_continues(self):
        code, output, _ = self.run_main(self.LAYOUT)
        self.assertEqual(code, 0)
        self.assertIn("has the partition table of the layout", output)

    def test_another_table_with_the_same_storage_continues(self):
        code, output, _ = self.run_main(entry(b"firmware-b", 0x620000, 0x600000) + self.STORAGE)
        self.assertEqual(code, 0)
        self.assertIn("replaces the table, and the storage is kept", output)

    def test_a_board_without_a_table_continues_and_does_not_announce_a_format(self):
        code, output, _ = self.run_main(b"")
        self.assertEqual(code, 0)
        self.assertIn("formats only blank storage", output)

    def test_another_storage_stops(self):
        for accept in (None, "", "0", "yes"):
            code, output, errors = self.run_main(entry(b"storage", 0x410000, 0xBF0000), accept)
            self.assertEqual(code, 1, accept)
            self.assertEqual(output, "")
            self.assertIn("all accounts and", errors)

    def test_another_storage_continues_when_the_user_accepts_it(self):
        code, output, _ = self.run_main(entry(b"storage", 0x410000, 0xBF0000), "1")
        self.assertEqual(code, 0)
        self.assertIn(f"{ACCEPT_VARIABLE}=1", output)


if __name__ == "__main__":
    unittest.main()
