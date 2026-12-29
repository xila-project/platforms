"""Tests for the component inventory of the board releases."""

import hashlib
import json
from pathlib import Path
import re
import tempfile
import tomllib
import unittest

import inventory
import publish_development

ROOT = Path(__file__).resolve().parents[2]
COMMIT = "f6fb655c9d" + "0" * 30
CORE = "https://github.com/xila-project/core?branch=main#19af7cff"
TREE = f"""0xila-board-demo v0.1.0 (/build/examples/boards/demo)|default,log-ring
1xila-little-fs v0.1.0 ({CORE})|default
2littlefs2-sys v0.4.0 ({CORE})|malloc
1portable-atomic v1.15.0|
1xila-little-fs v0.1.0 ({CORE})|std (*)
"""
ROOT_KEY = ("xila-board-demo", "0.1.0", "")
LITTLE_FS = ("xila-little-fs", "0.1.0", "19af7cff")
LITTLEFS2_SYS = ("littlefs2-sys", "0.4.0", "19af7cff")
ATOMIC = ("portable-atomic", "1.15.0", "")


def described(name, version, purl=None):
    return {"name": name, "version": version, "purl": purl or f"pkg:cargo/{name}@{version}"}


class BuildArguments(unittest.TestCase):
    def test_keeps_only_the_arguments_that_select_features(self):
        self.assertEqual(
            inventory.feature_arguments([
                "--features", "console_management", "--config",
                "profile.release-embedded.debug=false", "--no-default-features",
                "--features=wifi", "-F", "dac",
            ]),
            ["--features", "console_management", "--no-default-features",
             "--features", "wifi", "--features", "dac"],
        )

    def test_reads_the_record_of_a_firmware_build(self):
        with tempfile.TemporaryDirectory() as directory:
            record = Path(directory) / "board"
            record.write_text("esp\nxtensa-esp32-none-elf\nxila-board-demo\n--features\nwifi\n")
            self.assertEqual(
                inventory.read_record(record),
                ("esp", "xtensa-esp32-none-elf", "xila-board-demo", ["--features", "wifi"]),
            )
            with self.assertRaisesRegex(ValueError, "build the firmware"):
                inventory.read_record(Path(directory) / "other")


class Packages(unittest.TestCase):
    def test_parses_the_packages_and_their_dependencies(self):
        root, packages, edges = inventory.parse_tree(TREE)
        self.assertEqual(root, ROOT_KEY)
        self.assertEqual(set(packages), {ROOT_KEY, LITTLE_FS, LITTLEFS2_SYS, ATOMIC})
        self.assertEqual(edges[ROOT_KEY], {LITTLE_FS, ATOMIC})
        self.assertEqual(edges[LITTLE_FS], {LITTLEFS2_SYS})
        self.assertEqual(packages[LITTLE_FS]["features"], {"default", "std"})

    def test_rejects_an_unknown_line(self):
        with self.assertRaisesRegex(ValueError, "unexpected line"):
            inventory.parse_tree("[build-dependencies]\n")

    def test_takes_only_the_packages_of_the_build_from_the_descriptions(self):
        commit = "19af7cff" + "0" * 32
        git = f"pkg:cargo/littlefs2-sys@0.4.0?vcs_url=git%2Bhttps://github.com/x/y%40{commit}"
        descriptions = [
            described("littlefs2-sys", "0.4.0", git),
            # The same version from the registry, which the build does not use.
            described("littlefs2-sys", "0.4.0"),
            described("wasmi", "2.0.6"),
        ]
        selected = inventory.select_components({LITTLEFS2_SYS: {}}, descriptions)
        self.assertEqual(list(selected), [LITTLEFS2_SYS])
        self.assertEqual(selected[LITTLEFS2_SYS]["purl"], git)
        with self.assertRaisesRegex(ValueError, "0 components"):
            inventory.select_components({ATOMIC: {}}, descriptions)


class NativeCode(unittest.TestCase):
    def test_reads_the_version_of_a_native_library(self):
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            (directory / "littlefs").mkdir()
            (directory / "littlefs/lfs.h").write_text("#define LFS_VERSION 0x0002000b\n")
            components = inventory.native_components(
                {LITTLEFS2_SYS: {"source": CORE, "features": set()}},
                {LITTLEFS2_SYS: directory},
            )
        self.assertEqual(components[LITTLEFS2_SYS]["version"], "2.11")
        self.assertEqual(
            components[LITTLEFS2_SYS]["purl"],
            "pkg:github/littlefs-project/littlefs@v2.11",
        )

    def test_stops_on_native_code_that_it_does_not_know(self):
        key = ("new-sys", "1.0.0", "")
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            (directory / "library.c").write_text("")
            with self.assertRaisesRegex(ValueError, "new-sys 1.0.0 has native code"):
                inventory.native_components(
                    {key: {"source": None, "features": set()}}, {key: directory},
                )
            # The C code of the project itself is part of its package.
            self.assertEqual(inventory.native_components(
                {key: {"source": CORE, "features": set()}}, {key: directory},
            ), {})


class OtherComponents(unittest.TestCase):
    def test_reads_the_version_of_each_committed_bootloader(self):
        bootloaders = sorted((ROOT / "examples/boards").glob("*/bootloader.bin"))
        self.assertTrue(bootloaders)
        for path in bootloaders:
            with self.subTest(board=path.parent.name):
                component = inventory.bootloader_component(path)
                self.assertRegex(component["version"], r"^v\d+\.\d+")
                self.assertEqual(
                    component["hashes"][0]["content"],
                    hashlib.sha256(path.read_bytes()).hexdigest(),
                )

    def test_names_the_commit_of_the_standard_library(self):
        component = inventory.standard_library(
            "release: 1.100.0-nightly\ncommit-hash: 860c2973\n", "esp",
        )
        self.assertEqual(component["version"], "1.100.0-nightly")
        self.assertEqual(component["purl"], "pkg:github/esp-rs/rust@860c2973")

    def test_lists_the_bundles_of_the_profile_of_the_board(self):
        for board, profile in inventory.APPLICATION_PROFILES.items():
            names = (ROOT / f"tools/fs_image/profiles/{profile}.txt").read_text().split()
            components = inventory.application_components(board, ROOT, {})
            self.assertEqual(
                [item["name"] for item in components],
                ["dev.xila." + name.replace("_", "-") for name in names],
            )
        self.assertEqual(inventory.application_components("esp32-generic", ROOT, {}), [])

    def test_refuses_an_image_that_the_lock_does_not_describe(self):
        for environment in ({"XILA_BUNDLES_DIR": "bundles"},
                            {"XILA_IMAGE_PROFILE": "wt32-sc01-plus-clock"}):
            with self.subTest(environment=environment), self.assertRaises(ValueError):
                inventory.application_components("wt32-sc01-plus", ROOT, environment)

    def test_profiles_match_the_image_tasks_of_the_released_boards(self):
        tasks = tomllib.loads((ROOT / "mise.toml").read_text())["tasks"]
        seeded = {}
        for board in publish_development.BOARDS:
            run = tasks.get(f"image:{board}", {}).get("run", "")
            if call := re.search(r"board_storage_image\.sh \S+ (\S+) released ", run):
                seeded[board] = call[1]
        # The WT32-SC01 Plus task takes the profile from XILA_IMAGE_PROFILE.
        seeded["wt32-sc01-plus"] = "wt32-sc01-plus"
        self.assertEqual(seeded, inventory.APPLICATION_PROFILES)
        # The script prepares and seeds the bundle that the task names.
        script = (ROOT / "tools/dev/board_storage_image.sh").read_text()
        self.assertIn('--profile "$bundle"', script)
        self.assertIn('--bundle "$bundle"', script)


class Document(unittest.TestCase):
    def test_links_the_image_to_its_components(self):
        root, _, edges = inventory.parse_tree(TREE)
        components = {
            ROOT_KEY: {
                **described(*ROOT_KEY[:2], "pkg:cargo/xila-board-demo@0.1.0?download_url=file://."),
                "authors": [{"name": "A", "email": "a@example.org"}, {"email": "b@example.org"}],
            },
            LITTLE_FS: described(*LITTLE_FS[:2]),
            LITTLEFS2_SYS: described(*LITTLEFS2_SYS[:2]),
            ATOMIC: described(*ATOMIC[:2]),
        }
        native = {LITTLEFS2_SYS: {"bom-ref": "native:littlefs@2.11", "name": "littlefs"}}
        arguments = (
            "demo", COMMIT, "2026-12-22T00:00:00+00:00", [], root, components, edges,
            native, [{"bom-ref": "rust-standard-library", "name": "rust-standard-library"}],
            {"demo.bin": "a" * 64},
        )
        document = inventory.compose(*arguments)
        references = [item["bom-ref"] for item in document["components"]]
        self.assertEqual(len(references), len(set(references)))
        dependencies = {item["ref"]: item["dependsOn"] for item in document["dependencies"]}
        self.assertEqual(
            dependencies["image:demo"],
            [inventory.package_reference(ROOT_KEY), "rust-standard-library"],
        )
        self.assertEqual(
            dependencies[inventory.package_reference(LITTLEFS2_SYS)], ["native:littlefs@2.11"],
        )
        for targets in dependencies.values():
            self.assertLessEqual(set(targets), set(references))
        self.assertEqual(
            document["metadata"]["component"]["components"][0]["name"], "demo.bin",
        )
        serialized = json.dumps(document)
        self.assertNotIn("file://", serialized)
        self.assertNotIn("email", serialized)
        self.assertIn([{"name": "A"}], [item.get("authors") for item in document["components"]])
        self.assertIn(f"xila-project/platforms%40{COMMIT}", serialized)


if __name__ == "__main__":
    unittest.main()
