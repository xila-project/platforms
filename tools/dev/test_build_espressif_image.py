import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("build_espressif_image.sh")
CHECK = "ESP_RTOS_CONFIG_STACK_POINTER_RANGE_CHECK"
# `cargo tree` gives the features of the test. The build command ends the script.
RUSTUP = f"""#!/bin/sh
case "$1 $4" in
which*) echo rustc ;;
"run tree") echo "$*" >&2; echo "$FEATURES" ;;
*) echo "check=${{{CHECK}-on}}" >&2; exit 1 ;;
esac
"""


def build(features, *arguments):
    """The last line of the script is the value of the check: "on" is the default."""
    environment = {name: value for name, value in os.environ.items()
                   if name not in (CHECK, "XILA_MBX")}
    with tempfile.TemporaryDirectory() as directory:
        for name, text in (("rustup", RUSTUP), ("python3", "#!/bin/sh\n")):
            command = Path(directory, name)
            command.write_text(text)
            command.chmod(0o755)
        environment.update(FEATURES=features, PATH=f"{directory}:{environment['PATH']}")
        result = subprocess.run(
            ["bash", SCRIPT, "0", "0", "0", "esp32-c3-qemu", *arguments],
            cwd=SCRIPT.parents[2], env=environment, capture_output=True, text=True,
        )
    return result.stderr.strip().splitlines()


class StackPointerCheck(unittest.TestCase):
    """The check stays on in an image without programs on their own stack (decision 0125)."""

    def test_an_image_without_such_programs_keeps_the_check(self):
        for features in ("default,wifi", "wifi,stackful-test", ""):
            with self.subTest(features=features):
                self.assertEqual(build(features)[-1], "check=on")

    def test_an_image_with_such_programs_has_no_check(self):
        for features in ("stackful", "python,stackful,wifi", "python,stackful"):
            with self.subTest(features=features):
                self.assertEqual(build(features)[-1], "check=false")

    def test_cargo_resolves_the_features_that_the_build_selects(self):
        tree = build("", "elf", "--no-default-features", "--features", "shell")[0]
        self.assertIn("-p xila-board-esp32-c3-qemu --target riscv32imc-unknown-none-elf", tree)
        self.assertTrue(tree.endswith("--no-default-features --features shell"), tree)


if __name__ == "__main__":
    unittest.main()
