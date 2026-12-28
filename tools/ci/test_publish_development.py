"""Tests for the development pre-release publisher."""

from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

import publish_development
from publish_development import (
    board_file_names,
    bundle_file_names,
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
    def test_lists_the_62_board_files(self):
        names = board_file_names()
        self.assertEqual(len(names), 62)
        self.assertIn("nano-33-ble-install.json", names)
        self.assertIn("nano-33-ble.elf", names)
        self.assertIn("wt32-sc01-plus-bootloader.bin", names)
        self.assertNotIn("nano-33-ble-bootloader.bin", names)

    def test_lists_the_files_of_the_generic_boards(self):
        names = board_file_names()
        for board in ("esp32-generic", "esp32-s3-generic", "esp32-c3-generic",
                      "esp32-c6-generic"):
            with self.subTest(board=board):
                for suffix in (".bin", ".elf", "-storage.img", "-layout.toml",
                               "-install.json", "-update.json", "-bootloader.bin",
                               ".cdx.json", ".licenses.txt"):
                    self.assertIn(f"{board}{suffix}", names)

    def test_accepts_exactly_the_files_of_the_bundle(self):
        with tempfile.TemporaryDirectory() as directory:
            for name in bundle_file_names():
                (Path(directory) / name).write_bytes(b"x")
            self.assertEqual(check_bundle(directory), sorted(bundle_file_names()))
            (Path(directory) / "extra.bin").write_bytes(b"x")
            with self.assertRaisesRegex(ValueError, "unexpected"):
                check_bundle(directory)

    def test_rejects_a_missing_file(self):
        for missing in ("wt32-sc01-update.json", "release.json"):
            with self.subTest(missing=missing), tempfile.TemporaryDirectory() as directory:
                for name in bundle_file_names() - {missing}:
                    (Path(directory) / name).write_bytes(b"x")
                with self.assertRaisesRegex(ValueError, f"missing \\['{missing}'\\]"):
                    check_bundle(directory)


class ExistenceChecks(unittest.TestCase):
    """The immutability guard fails closed: only a clear "not found" is absent."""

    TAG = "development-2026-12-12-f6fb655c9d"

    def run_command(self, returncode, output=""):
        completed = subprocess.CompletedProcess(
            args=["gh"], returncode=returncode, stdout=output,
        )
        return mock.patch.object(
            publish_development.subprocess, "run", return_value=completed,
        )

    def test_release_exists_is_true_when_the_release_is_found(self):
        with self.run_command(0, "{}"):
            self.assertTrue(publish_development.release_exists(self.TAG))

    def test_release_exists_is_false_only_on_an_http_404(self):
        # The output of `gh api` 2.106.1 for a missing release.
        output = (
            '{"message":"Not Found","documentation_url":"https://docs.github.com/'
            'rest/releases/releases#get-a-release-by-tag-name","status":"404"}'
            "gh: Not Found (HTTP 404)\n"
        )
        with self.run_command(1, output):
            self.assertFalse(publish_development.release_exists(self.TAG))

    def test_release_exists_stops_on_any_other_error(self):
        for output in ("gh: HTTP 500 (Internal Server Error)",
                       "gh: Could not resolve api.github.com",
                       "gh: To use GitHub CLI, you must first authenticate", ""):
            with self.subTest(output=output), self.run_command(1, output):
                with self.assertRaisesRegex(RuntimeError, "cannot tell"):
                    publish_development.release_exists(self.TAG)

    def test_tag_exists_is_true_when_the_ref_is_listed(self):
        with self.run_command(0, f"abc123\trefs/tags/{self.TAG}\n"):
            self.assertTrue(publish_development.tag_exists(self.TAG))

    def test_tag_exists_is_false_only_on_the_no_match_exit_code(self):
        with self.run_command(2, ""):
            self.assertFalse(publish_development.tag_exists(self.TAG))

    def test_tag_exists_stops_on_any_other_exit_code(self):
        for returncode, output in ((1, ""), (128, "fatal: could not read from remote")):
            with self.subTest(returncode=returncode), self.run_command(returncode, output):
                with self.assertRaisesRegex(RuntimeError, "cannot tell"):
                    publish_development.tag_exists(self.TAG)


class Publish(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.directory = Path(self.temporary.name)
        for name in bundle_file_names():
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

    def test_stops_when_an_existence_check_fails(self):
        # A broken `gh` or `git` must not look like "the tag does not exist".
        _, tag_exists = self.patch_checks()
        with mock.patch.object(
            publish_development, "release_exists", side_effect=RuntimeError("gh is broken"),
        ), tag_exists:
            with self.assertRaisesRegex(RuntimeError, "gh is broken"):
                publish(COMMIT, self.directory)

    def test_creates_a_prerelease_that_holds_the_bundle(self):
        calls = []

        digest_lists = []
        published = [*bundle_file_names(), "SHA256SUMS"]

        def fake_github(*arguments):
            calls.append(arguments)
            if arguments[:2] == ("release", "create"):
                digest_lists.append(Path(arguments[-1]).read_text())
            if arguments[:2] == ("release", "view") and arguments[2] == development_tag(COMMIT):
                return json.dumps({
                    "isPrerelease": True,
                    "assets": [{"name": name} for name in published],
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
            [str(self.directory / name) for name in sorted(bundle_file_names())],
        )
        digest = hashlib.sha256(b"x").hexdigest()
        self.assertEqual(
            digest_lists,
            ["".join(f"{digest}  {name}\n" for name in sorted(bundle_file_names()))],
        )
        self.assertEqual(create[-1], str(self.directory.parent / "SHA256SUMS"))
        # The notes file and the digest list are removed after the upload.
        self.assertFalse(list(self.directory.parent.glob("*-notes.md")))
        self.assertFalse((self.directory.parent / "SHA256SUMS").exists())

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
