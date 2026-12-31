import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("build_espressif_image.sh")
CHECK = "ESP_RTOS_CONFIG_STACK_POINTER_RANGE_CHECK"
# The first command that the script starts is `python3`. This one ends the script.
STOP = f'#!/bin/sh\necho "check=${{{CHECK}-on}}" >&2\nexit 1\n'


def stack_pointer_check(*arguments, board="esp32-c3-qemu"):
    """The value of the check that the script gives to a build: "on" is the default."""
    environment = {name: value for name, value in os.environ.items() if name != CHECK}
    with tempfile.TemporaryDirectory() as directory:
        command = Path(directory, "python3")
        command.write_text(STOP)
        command.chmod(0o755)
        environment["PATH"] = f"{directory}:{environment['PATH']}"
        result = subprocess.run(
            ["bash", SCRIPT, "0", "0", "0", board, *arguments],
            cwd=SCRIPT.parents[2], env=environment, capture_output=True, text=True,
        )
    return result.stderr.strip().removeprefix("check=")


class StackPointerCheck(unittest.TestCase):
    """The check stays on in an image without programs on their own stack (decision 0125)."""

    def test_an_image_without_such_programs_keeps_the_check(self):
        for arguments in (
            [],
            ["elf"],
            ["application", "--features", "console_management,native-executables"],
            ["--features", "python-tools,micropython"],
        ):
            with self.subTest(arguments=arguments):
                self.assertEqual(stack_pointer_check(*arguments), "on")

    def test_an_image_with_such_programs_has_no_check(self):
        for arguments in (
            ["--features", "python"],
            ["application", "--features", "shell,python-full,wifi"],
            ["--features=python", "--release"],
            ["-Fpython"],
            ["--features", "python-files"],
            ["elf", "--features", "native-linked,python-full"],
            ["--features", "firmware/native-dev"],
        ):
            with self.subTest(arguments=arguments):
                self.assertEqual(stack_pointer_check(*arguments), "false")

    def test_the_s3_emulator_always_has_native_programs(self):
        self.assertEqual(stack_pointer_check(board="esp32-s3-qemu"), "false")


if __name__ == "__main__":
    unittest.main()
