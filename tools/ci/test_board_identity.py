"""Tests for tools/dev/board_identity.py and for the firmware builds that use it."""
import hashlib
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "dev"))

import board_identity  # noqa: E402
from package_board import BOARD_DIRECTORIES  # noqa: E402
import size_report  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
DIRECTORIES = sorted(
    path.parent for path in (*ROOT.glob("examples/boards/*/Cargo.toml"),
                             ROOT / "examples/nano_33_ble/Cargo.toml")
)
ESPRESSIF_BUILD = "tools/dev/build_espressif_image.sh"
CORTEX_M_BUILD = "tools/dev/build_cortex_m.sh"


def package(directory):
    return tomllib.loads((directory / "Cargo.toml").read_text())["package"]["name"]


class Identity(unittest.TestCase):
    def test_every_board_has_a_name_and_a_layout(self):
        names = set()
        for directory in DIRECTORIES:
            with self.subTest(directory=directory.name):
                identity = board_identity.identity(directory)
                self.assertEqual(identity.keys(), {"XILA_BOARD", "XILA_FLASH_LAYOUT"})
                self.assertRegex(identity["XILA_BOARD"], r"\A[a-z0-9]+(-[a-z0-9]+)+\Z")
                self.assertRegex(identity["XILA_FLASH_LAYOUT"], r"\Asha256:[0-9a-f]{64}\Z")
                names.add(identity["XILA_BOARD"])
        self.assertEqual(len(names), len(DIRECTORIES))
        # A host finds the release files and the budgets with the same name.
        self.assertLessEqual(BOARD_DIRECTORIES.keys() | size_report.load_budgets().keys(), names)
        for name, directory in BOARD_DIRECTORIES.items():
            self.assertEqual(board_identity.identity(ROOT / directory)["XILA_BOARD"], name)

    def test_the_layout_is_the_partition_table_of_an_update_manifest(self):
        directory = ROOT / "examples/boards/wt32-sc01-plus"
        with tempfile.TemporaryDirectory() as temporary:
            table = Path(temporary) / "table.bin"
            subprocess.run(
                ["nanoflash", "layout", "write", str(directory / "layout.toml"),
                 "--format", "espressif", "--output", str(table)],
                check=True, stdout=subprocess.DEVNULL,
            )
            content = table.read_bytes()
        self.assertEqual(len(content), 3072)
        self.assertEqual(
            board_identity.identity(directory)["XILA_FLASH_LAYOUT"],
            "sha256:" + hashlib.sha256(content).hexdigest(),
        )

    def test_a_board_without_a_partition_table_lists_its_partitions(self):
        for name, first in (("nano_33_ble", b"bootloader 0x0 0x10000\n"),
                            ("boards/esp32-p4-function-ev-board", b"factory 0x10000 0x300000\n")):
            content = board_identity.layout_content(ROOT / "examples" / name)
            self.assertTrue(content.startswith(first), content)

    def test_only_a_change_of_a_partition_changes_the_layout(self):
        for name, file, size, other in (
            ("boards/wt32-sc01", "layout.toml", 'size = "0xD0000"', 'size = "0xC0000"'),
            ("nano_33_ble", "layout.toml", 'size = "448 KiB"', 'size = "444 KiB"'),
            ("boards/esp32-c3-qemu", "partitions.csv", "0x1F0000", "0x1E0000"),
        ):
            with self.subTest(board=name), tempfile.TemporaryDirectory() as temporary:
                directory = Path(temporary) / "board"
                directory.mkdir()
                shutil.copy(ROOT / "examples" / name / file, directory)
                before = board_identity.identity(directory)
                path = directory / file
                text = path.read_text()
                self.assertEqual(text.count(size), 1)
                path.write_text("# A comment.\n" + text)
                self.assertEqual(board_identity.identity(directory), before)
                path.write_text(text.replace(size, other))
                self.assertNotEqual(board_identity.identity(directory), before)


class Builds(unittest.TestCase):
    def setUp(self):
        self.tasks = {}
        for name in ("mise.toml", "mise.ci.toml", "mise.development.toml"):
            self.tasks |= tomllib.loads((ROOT / name).read_text()).get("tasks", {})
        # The Renode tests of the STM32F746G-DISCO build their firmware in this script.
        script = "tools/dev/stm32_renode_test.sh"
        self.tasks[script] = {"run": (ROOT / script).read_text()}

    def test_every_firmware_build_sets_the_identity_of_its_board(self):
        packages = {package(directory): directory.relative_to(ROOT) for directory in DIRECTORIES}
        for name, task in self.tasks.items():
            run = str(task.get("run", "")).replace("\\\n", " ")
            for line in run.splitlines():
                built = re.search(r"\bcargo (?:build|rustc)\b.* -p (\S+)", line)
                if built is None or built[1] not in packages:
                    continue
                with self.subTest(task=name):
                    before = run[:run.index("cargo ")].splitlines()
                    self.assertIn(f"identity=$(python3 tools/dev/board_identity.py {packages[built[1]]})", before)
                    self.assertIn('eval "$identity"', before)

    def test_every_board_has_a_build_with_an_identity(self):
        for directory in DIRECTORIES:
            name = directory.name.replace("_", "-")
            with self.subTest(board=name):
                run = self.tasks[f"build:{name}"]["run"]
                self.assertTrue(
                    re.search(rf"{re.escape(ESPRESSIF_BUILD)} .* {re.escape(name)}\b", run)
                    or f"{CORTEX_M_BUILD} {directory.relative_to(ROOT)} " in run,
                    run,
                )

    def test_the_espressif_build_sets_the_identity_before_cargo(self):
        lines = (ROOT / ESPRESSIF_BUILD).read_text().splitlines()
        index = lines.index('identity=$(python3 tools/dev/board_identity.py "$directory")')
        self.assertEqual(lines[index + 1], 'eval "$identity"')
        self.assertLess(index, next(i for i, line in enumerate(lines) if line.startswith("build_args=(")))

    def test_the_cortex_m_build_sets_the_identity_before_cargo(self):
        lines = (ROOT / CORTEX_M_BUILD).read_text().splitlines()
        index = lines.index('identity=$(python3 tools/dev/board_identity.py "$directory")')
        self.assertEqual(lines[index + 1], 'eval "$identity"')
        builds = [i for i, line in enumerate(lines) if re.search(r"\bcargo (check|build) ", line)]
        self.assertEqual(len(builds), 2)
        for build in builds:
            self.assertGreater(build, index)
            # The identity and the package come from the same directory.
            self.assertIn('--manifest-path "$directory/Cargo.toml"', lines[build])


if __name__ == "__main__":
    unittest.main()
