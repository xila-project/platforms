"""Tests for the development pre-release publisher."""

from datetime import datetime, timezone
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import publish_development
from publish_development import (
    board_file_names,
    check_bundle,
    development_tag,
    publish,
)

COMMIT = "f6fb655c9d" + "0" * 30


class DevelopmentTag(unittest.TestCase):
    def test_names_the_utc_date_and_the_short_commit(self):
        now = datetime(2026, 12, 12, 18, 30, tzinfo=timezone.utc)
        self.assertEqual(
            development_tag(COMMIT, now), f"development-2026-12-12-{COMMIT[:10]}"
        )

    def test_uses_utc_not_the_local_time_zone(self):
        late = datetime(2026, 12, 12, 23, 30, tzinfo=timezone.utc)
        self.assertTrue(development_tag(COMMIT, late).startswith("development-2026-12-12-"))

    def test_rejects_a_commit_that_is_not_a_full_hexadecimal_revision(self):
        for invalid in ("f6fb655", "main", COMMIT[:-1], "z" * 40):
            with self.subTest(invalid=invalid):
                with self.assertRaisesRegex(ValueError, "40 hexadecimal"):
                    development_tag(invalid)


class BoardBundle(unittest.TestCase):
    def test_lists_the_17_board_files(self):
        names = board_file_names()
        self.assertEqual(len(names), 17)
        self.assertIn("nano-33-ble-install.json", names)
        self.assertIn("wt32-sc01-plus-bootloader.bin", names)
        self.assertNotIn("nano-33-ble-bootloader.bin", names)

    def test_accepts_exactly_the_board_files(self):
        with tempfile.TemporaryDirectory() as directory:
            for name in board_file_names():
                (Path(directory) / name).write_bytes(b"x")
            self.assertEqual(check_bundle(directory), sorted(board_file_names()))
            (Path(directory) / "extra.bin").write_bytes(b"x")
            with self.assertRaisesRegex(ValueError, "unexpected"):
                check_bundle(directory)

    def test_rejects_a_missing_file(self):
        with tempfile.TemporaryDirectory() as directory:
            for name in board_file_names():
                if name != "wt32-sc01-update.json":
                    (Path(directory) / name).write_bytes(b"x")
            with self.assertRaisesRegex(ValueError, "missing"):
                check_bundle(directory)


class Publish(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.directory = Path(self.temporary.name)
        for name in board_file_names():
            (self.directory / name).write_bytes(b"x")

    def tearDown(self):
        self.temporary.cleanup()

    def patch_checks(self, release=False, tag=False):
        return (
            mock.patch.object(publish_development, "release_exists", return_value=release),
            mock.patch.object(publish_development, "tag_exists", return_value=tag),
        )

    def test_refuses_an_existing_release(self):
        release_exists, tag_exists = self.patch_checks(release=True)
        with release_exists, tag_exists:
            with self.assertRaisesRegex(ValueError, "immutable"):
                publish(COMMIT, self.directory)

    def test_refuses_an_existing_tag(self):
        release_exists, tag_exists = self.patch_checks(tag=True)
        with release_exists, tag_exists:
            with self.assertRaisesRegex(ValueError, "immutable"):
                publish(COMMIT, self.directory)

    def test_rejects_a_malformed_commit_before_any_publish(self):
        with self.assertRaisesRegex(ValueError, "40 hexadecimal"):
            publish("main", self.directory)

    def test_creates_a_prerelease_that_holds_the_bundle(self):
        calls = []

        def fake_github(*arguments):
            calls.append(arguments)
            if arguments[:2] == ("release", "view") and arguments[2] == development_tag(COMMIT):
                return json.dumps({
                    "isPrerelease": True,
                    "assets": [{"name": name} for name in board_file_names()],
                })
            return ""

        release_exists, tag_exists = self.patch_checks()
        with release_exists, tag_exists, \
                mock.patch.object(publish_development, "github", side_effect=fake_github):
            tag = publish(COMMIT, self.directory)
        self.assertEqual(tag, development_tag(COMMIT))
        create = next(call for call in calls if call[:2] == ("release", "create"))
        self.assertIn("--prerelease", create)
        self.assertIn("--target", create)
        self.assertIn(COMMIT, create)
        self.assertEqual(
            [argument for argument in create if str(self.directory) in argument],
            [str(self.directory / name) for name in sorted(board_file_names())],
        )
        # The notes file is removed after the upload.
        self.assertFalse(list(self.directory.parent.glob("*-notes.md")))

    def test_fails_when_the_release_does_not_hold_the_bundle(self):
        def fake_github(*arguments):
            if arguments[:2] == ("release", "view"):
                return json.dumps({"isPrerelease": True, "assets": [{"name": "nano-33-ble.bin"}]})
            return ""

        release_exists, tag_exists = self.patch_checks()
        with release_exists, tag_exists, \
                mock.patch.object(publish_development, "github", side_effect=fake_github):
            with self.assertRaisesRegex(ValueError, "does not hold the board bundle"):
                publish(COMMIT, self.directory)


if __name__ == "__main__":
    unittest.main()
