"""Check which publisher key seed preparation passes to archive verification."""
import base64
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from prepare_seed import prepare


class PrepareSeedTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        self.lockfile = self.directory / "bundles.lock.json"
        self.output = self.directory / "bundles"
        self.applications = {
            name: {
                "name": f"dev.xila.{name.replace('_', '-')}",
                "version": "0.3.0",
                "url": f"https://example.org/{name}.xpk",
                "sha256": hashlib.sha256(name.encode()).hexdigest(),
                "publisher_key": base64.b64encode(bytes([index]) * 32).decode(),
            }
            for index, name in enumerate(
                (ROOT / "tools/fs_image/profiles/native.txt").read_text().split(), start=1
            )
        }

    def write_lock(self, **fields):
        self.lockfile.write_text(json.dumps({"applications": self.applications, **fields}))

    @patch("prepare_seed.fetch")
    @patch("prepare_seed.subprocess.run")
    def test_verifies_each_archive_with_its_own_pinned_key(self, run, fetch):
        self.write_lock()
        fetch.side_effect = lambda item, lockfile, destination: destination

        def verify(arguments, *, check):
            self.assertTrue(check)
            identifier = arguments[3]
            item = next(item for item in self.applications.values() if item["name"] == identifier)
            self.assertEqual(Path(arguments[6]).read_bytes(), base64.b64decode(item["publisher_key"]))
            Path(arguments[5]).mkdir()

        run.side_effect = verify
        prepare("native", self.lockfile, self.output, Path(sys.executable))
        self.assertEqual(run.call_count, len(self.applications))
        self.assertEqual({path.name for path in self.output.iterdir()},
                         {item["name"] for item in self.applications.values()})

    @patch("prepare_seed.fetch")
    def test_remote_archive_requires_its_own_pinned_key(self, fetch):
        key = self.applications["calculator"].pop("publisher_key")
        self.write_lock(publisher_key=key)
        with self.assertRaisesRegex(ValueError, "missing publisher_key for calculator"):
            prepare("native", self.lockfile, self.output, Path(sys.executable))
        fetch.assert_not_called()
        self.assertFalse(self.output.exists())
