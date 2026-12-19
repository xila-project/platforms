import argparse
import unittest

from espressif_layout_check import (
    BLANK,
    DIFFERENT,
    SAME,
    TABLE_LENGTH,
    compare,
    parse_region,
    refusal,
)


def table(*entries):
    """A partition table with one 32-byte entry for each byte value."""
    return b"".join(bytes([0xAA, 0x50, value]) + bytes(29) for value in entries)


class CompareTest(unittest.TestCase):
    def test_equal_tables_are_the_same(self):
        generated = table(1, 2).ljust(TABLE_LENGTH, b"\xff")
        self.assertEqual(compare(generated, generated), SAME)

    def test_a_short_generated_table_is_padded_with_erased_bytes(self):
        board = table(1, 2).ljust(TABLE_LENGTH, b"\xff")
        self.assertEqual(compare(board, table(1, 2)), SAME)

    def test_an_erased_board_has_no_table(self):
        self.assertEqual(compare(b"\xff" * TABLE_LENGTH, table(1)), BLANK)

    def test_another_table_differs(self):
        board = table(1, 3).ljust(TABLE_LENGTH, b"\xff")
        self.assertEqual(compare(board, table(1, 2)), DIFFERENT)

    def test_a_change_after_the_entries_differs(self):
        board = bytearray(table(1).ljust(TABLE_LENGTH, b"\xff"))
        board[TABLE_LENGTH - 1] = 0
        self.assertEqual(compare(bytes(board), table(1)), DIFFERENT)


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
        self.assertIn("read-flash --chip esp32s3", message)
        self.assertIn("0x410000 0xbf0000 storage-backup.bin", message)
        self.assertIn("full installation", message)
        self.assertIn("XILA_ACCEPT_LAYOUT_CHANGE=1", message)


if __name__ == "__main__":
    unittest.main()
