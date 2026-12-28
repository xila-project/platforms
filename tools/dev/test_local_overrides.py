import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("local_overrides.py")
CORE = "https://github.com/xila-project/core"


class LocalOverrides(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        for repository in ("core", "platforms", "applications"):
            self.write(f"{repository}/Cargo.toml", "[workspace]\n")
        for name in ("littlefs2-sys", "xila-file-system"):
            self.write(f"core/libraries/{name}/Cargo.toml", f'[package]\nname = "{name}"\n')

    def write(self, path, text):
        path = self.root / path
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def patches(self):
        output = self.root / "local.toml"
        subprocess.run([sys.executable, SCRIPT, "--output", output,
                        *(argument for repository in ("core", "platforms", "applications")
                          for argument in (f"--{repository}", self.root / repository))], check=True)
        return tomllib.loads(output.read_text())["patch"]

    def test_core_crates_replace_the_repository_address(self):
        patches = self.patches()
        self.assertEqual(set(patches[CORE]), {"littlefs2-sys", "xila-file-system"})
        self.assertEqual(patches["crates-io"], {})

    def test_registry_patches_from_a_xila_repository_use_the_local_crate(self):
        # Cargo keeps the commit of the lockfile for these crates unless the
        # configuration replaces the same registry crate.
        self.write("applications/Cargo.toml", f"""
[patch.crates-io]
littlefs2-sys = {{ git = "{CORE}", branch = "main" }}
smoltcp = {{ git = "https://github.com/smoltcp-rs/smoltcp", rev = "278d3b40" }}
""")
        self.assertEqual(self.patches()["crates-io"],
                         {"littlefs2-sys": {"path": str(self.root / "core/libraries/littlefs2-sys")}})


if __name__ == "__main__":
    unittest.main()
