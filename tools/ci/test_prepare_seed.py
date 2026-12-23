"""Check which publisher key seed preparation passes to archive verification."""
import base64
import hashlib
from http.client import IncompleteRead
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
from urllib.error import HTTPError

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from prepare_seed import PROFILES, RETRY_DELAYS, fetch, prepare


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
                "publisher_key": "ed25519:" + base64.b64encode(bytes([index]) * 32).decode(),
                "repository": "xila",
                "key_generation": index,
            }
            for index, name in enumerate(
                (ROOT / "tools/fs_image/profiles/native.txt").read_text().split(), start=1
            )
        }

    def write_lock(self, **fields):
        self.lockfile.write_text(json.dumps({"applications": self.applications, **fields}))

    def test_every_seeded_application_pins_a_tagged_publisher_key(self):
        lock = json.loads((ROOT / "tools/fs_image/profiles/bundles.lock.json").read_text())
        sizes = {"ed25519": 32, "ed25519+slh-dsa-sha2-128s": 64}
        for profile in PROFILES:
            for name in (ROOT / f"tools/fs_image/profiles/{profile}.txt").read_text().split():
                item = lock["applications"][name]
                self.assertEqual(item["name"], f"dev.xila.{name.replace('_', '-')}")
                suite, key = item["publisher_key"].split(":")
                self.assertEqual(len(base64.b64decode(key, validate=True)), sizes[suite], name)

    def test_every_seeded_application_names_a_seeded_repository(self):
        lock = json.loads((ROOT / "tools/fs_image/profiles/bundles.lock.json").read_text())
        repositories = {path.stem for path in (ROOT / "tools/fs_image/repositories").glob("*.json")}
        for name, item in lock["applications"].items():
            self.assertIn(item["repository"], repositories, name)
            self.assertGreaterEqual(item["key_generation"], 1, name)

    @patch("prepare_seed.time.sleep")
    @patch("prepare_seed.urllib.request.urlopen")
    def test_a_refused_download_is_tried_again(self, urlopen, sleep):
        item = {"url": "https://example.org/clock.xpk"}
        destination = self.directory / "clock.xpk"
        refused = HTTPError(item["url"], 403, "Forbidden", None, None)
        urlopen.side_effect = [refused, IncompleteRead(b"arc"), io.BytesIO(b"archive")]
        fetch(item, self.lockfile, destination)
        self.assertEqual(destination.read_bytes(), b"archive")
        self.assertEqual(sleep.call_count, 2)

        urlopen.side_effect = [refused] * (len(RETRY_DELAYS) + 1)
        with self.assertRaises(HTTPError):
            fetch(item, self.lockfile, destination)

    @patch("prepare_seed.fetch")
    @patch("prepare_seed.subprocess.run")
    def test_verifies_each_archive_with_its_own_pinned_key(self, run, fetch):
        self.write_lock()
        fetch.side_effect = lambda item, lockfile, destination: destination

        def verify(arguments, *, check):
            self.assertTrue(check)
            identifier = arguments[3]
            item = next(item for item in self.applications.values() if item["name"] == identifier)
            self.assertEqual(arguments[6:9], [item["publisher_key"], "xila", str(item["key_generation"])])
            Path(arguments[5]).mkdir()
            Path(arguments[9]).write_text(identifier)

        run.side_effect = verify
        prepare("native", self.lockfile, self.output, Path(sys.executable))
        self.assertEqual(run.call_count, len(self.applications))
        identifiers = {item["name"] for item in self.applications.values()}
        self.assertEqual({path.name for path in self.output.iterdir()}, identifiers | {"origins"})
        # The record of each application, at the name that the installer reads.
        self.assertEqual({path.name: path.read_text() for path in (self.output / "origins").iterdir()},
                         {f"{identifier}.json": identifier for identifier in identifiers})

    @patch("prepare_seed.fetch")
    def test_remote_archive_requires_its_repository_and_generation(self, fetch):
        for field in ("repository", "key_generation"):
            with self.subTest(field=field):
                value = self.applications["calculator"].pop(field)
                self.write_lock()
                with self.assertRaisesRegex(KeyError, field):
                    prepare("native", self.lockfile, self.output, Path(sys.executable))
                self.applications["calculator"][field] = value
        fetch.assert_not_called()
        self.assertFalse(self.output.exists())

    @patch("prepare_seed.fetch")
    def test_remote_archive_requires_its_own_pinned_key(self, fetch):
        key = self.applications["calculator"].pop("publisher_key")
        self.write_lock(publisher_key=key)
        with self.assertRaisesRegex(ValueError, "missing publisher_key for calculator"):
            prepare("native", self.lockfile, self.output, Path(sys.executable))
        fetch.assert_not_called()
        self.assertFalse(self.output.exists())

    @patch("prepare_seed.fetch")
    def test_rejects_an_untagged_publisher_key(self, fetch):
        item = self.applications["calculator"]
        item["publisher_key"] = item["publisher_key"].removeprefix("ed25519:")
        self.write_lock()
        with self.assertRaisesRegex(ValueError, "publisher_key must be <suite>:<base64> for calculator"):
            prepare("native", self.lockfile, self.output, Path(sys.executable))
        fetch.assert_not_called()
        self.assertFalse(self.output.exists())
