"""Tests for tools/dev/path_remapping.py."""
import json
from pathlib import Path
import shlex
import subprocess
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "dev"))

import path_remapping  # noqa: E402

PAIRS = [("/home/builder/xila", ".")]
FLAGS = ["--remap-path-prefix=/home/builder/xila=.", "--remap-path-scope=macro"]
TARGET = "thumbv7em-none-eabihf"


def shell(environment):
    """Run the `shell` output and return the arguments and the variable."""
    script = path_remapping.output("shell", TARGET, PAIRS, environment)
    script += '\nprintf "%s\\0" "${CARGO_ENCODED_RUSTFLAGS-unset}" "$@"'
    values = subprocess.run(
        ["sh", "-c", script], check=True, capture_output=True, text=True, env={}
    ).stdout.split("\0")[:-1]
    return values[1:], values[0]


class PathRemapping(unittest.TestCase):
    def test_configuration_argument_without_caller_flags(self):
        arguments, variable = shell({})
        self.assertEqual(variable, "unset")
        self.assertEqual(arguments[0], "--config")
        key, value = arguments[1].split("=", 1)
        self.assertEqual(key, f"target.{TARGET}.rustflags")
        self.assertEqual(json.loads(value), FLAGS)

    def test_keeps_the_mappings_after_the_flags_of_the_caller(self):
        for environment, caller in (
            ({"RUSTFLAGS": " -C  opt-level=s "}, ["-C", "opt-level=s"]),
            ({"RUSTFLAGS": ""}, []),
            ({"CARGO_ENCODED_RUSTFLAGS": "--cfg\x1fa='b c'"}, ["--cfg", "a='b c'"]),
            ({"CARGO_ENCODED_RUSTFLAGS": "-g", "RUSTFLAGS": "-O"}, ["-g"]),
        ):
            with self.subTest(environment=environment):
                arguments, variable = shell(environment)
                self.assertEqual(arguments, [])
                self.assertEqual(variable.split("\x1f"), [*caller, *FLAGS])
                self.assertEqual(
                    path_remapping.output("encoded", TARGET, PAIRS, environment),
                    variable,
                )


if __name__ == "__main__":
    unittest.main()
