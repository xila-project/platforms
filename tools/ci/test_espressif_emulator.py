"""Tests of the Espressif emulator scripts of tools/dev.

No toolchain, emulator or network is used.
"""

import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools" / "dev"))

import espressif_smoke  # noqa: E402

BUILD = ROOT / "tools" / "dev" / "build_espressif_image.sh"
INSTALL = ROOT / "tools" / "dev" / "install_espressif_emulator.sh"
WIDTH, HEIGHT = espressif_smoke.WIDTH, espressif_smoke.HEIGHT
WHITE, BLACK = b"\xff\xff\xff", b"\0\0\0"


class EspClang(unittest.TestCase):
    def find(self, root):
        function = re.search(
            r"^esp_clang_directory\(\) \{$.*?^\}$", BUILD.read_text(encoding="utf-8"),
            re.MULTILINE | re.DOTALL,
        ).group(0)
        return subprocess.run(
            ["bash", "-c", f'set -euo pipefail\n{function}\nesp_clang_directory "$1"', "bash", root],
            capture_output=True, text=True,
        )

    def test_the_newest_clang_is_used(self):
        with tempfile.TemporaryDirectory() as root:
            for version in ("esp-9.0.0_1", "esp-22.1.4_2", "esp-21.1.3_3"):
                (Path(root) / "xtensa-esp32-elf-clang" / version / "esp-clang" / "lib").mkdir(
                    parents=True
                )
            result = self.find(root)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            result.stdout.strip(), f"{root}/xtensa-esp32-elf-clang/esp-22.1.4_2/esp-clang"
        )

    def test_a_toolchain_without_clang_is_an_error(self):
        with tempfile.TemporaryDirectory() as root:
            result = self.find(root)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "")
        self.assertIn("Expected the Espressif clang", result.stderr)


class Install(unittest.TestCase):
    def install(self, directory, checksum_status):
        """Run the espflash installation with a download that reaches no network."""
        tools = directory / "bin"
        tools.mkdir()
        arguments = directory / "curl-arguments"
        scripts = {
            "curl": f'echo "$*" > {arguments}\n'
                    'while [ "$1" != --output ]; do shift; done\necho archive > "$2"',
            "sha256sum": f"cat > /dev/null\nexit {checksum_status}",
            "unzip": 'printf "#!/bin/sh\\necho espflash\\n" > "$4/espflash"\n'
                     'chmod +x "$4/espflash"',
        }
        for name, body in scripts.items():
            (tools / name).write_text(f"#!/bin/sh\n{body}\n", encoding="utf-8")
            (tools / name).chmod(0o755)
        result = subprocess.run(
            ["bash", str(INSTALL), "--espflash-only", "1.0.0"], cwd=directory,
            capture_output=True, text=True,
            env=os.environ | {"PATH": f"{tools}:{os.environ['PATH']}"},
        )
        installed = directory / "target" / "espressif-emulator" / "tools"
        files = sorted(str(path.relative_to(installed)) for path in installed.rglob("*"))
        return result, files, arguments.read_text(encoding="utf-8")

    def test_the_archive_does_not_stay_in_the_installation(self):
        with tempfile.TemporaryDirectory() as directory:
            result, files, arguments = self.install(Path(directory), 0)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(files, ["espflash-1.0.0", "espflash-1.0.0/espflash"])
        self.assertIn("--max-time", arguments)

    def test_a_wrong_checksum_leaves_no_download(self):
        with tempfile.TemporaryDirectory() as directory:
            result, files, _ = self.install(Path(directory), 1)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(files, [])


class Frame(unittest.TestCase):
    def check(self, pixel):
        with tempfile.TemporaryDirectory() as directory:
            screen = Path(directory) / "screen.ppm"
            screen.write_bytes(
                b"P6\n%d %d\n255\n" % (WIDTH, HEIGHT)
                + b"".join(pixel(x, y) for y in range(HEIGHT) for x in range(WIDTH))
            )
            espressif_smoke.check_frame(screen)
            self.assertTrue(screen.with_suffix(".png").is_file())

    def test_a_label_on_a_white_screen_is_accepted(self):
        self.check(lambda x, y: BLACK if 20 <= x < 140 and 58 <= y < 62 else WHITE)

    def test_a_blank_frame_is_rejected(self):
        with self.assertRaises(espressif_smoke.SmokeError):
            self.check(lambda x, y: WHITE)

    def test_a_garbage_frame_is_rejected(self):
        with self.assertRaises(espressif_smoke.SmokeError):
            self.check(lambda x, y: bytes(((x * 7) % 256, (y * 5) % 256, (x + y) % 256)))

    def test_dark_pixels_outside_the_label_rows_are_rejected(self):
        with self.assertRaises(espressif_smoke.SmokeError):
            self.check(lambda x, y: BLACK if 20 <= x < 140 and y < 4 else WHITE)


class FlashCopies(unittest.TestCase):
    def test_only_the_flash_images_are_removed(self):
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            for name in ("flash.bin", "flash-with-sdk-images.bin", "uart.log", "screen.png"):
                (directory / name).write_bytes(b"")
            espressif_smoke.remove_flash_copies({directory})
            self.assertEqual(
                sorted(path.name for path in directory.iterdir()), ["screen.png", "uart.log"]
            )


if __name__ == "__main__":
    unittest.main()
