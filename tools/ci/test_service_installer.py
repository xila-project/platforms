"""A firmware with packaged services must also install them from packages."""

import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
INSTALLER = "xila-package-application"


def read(path):
    return tomllib.loads(path.read_text(encoding="utf-8"))


class ServiceInstallerTest(unittest.TestCase):
    def test_services_enable_the_installer_part(self):
        workspace = read(ROOT / "Cargo.toml")["workspace"]["dependencies"]
        aliases = {
            name
            for name, value in workspace.items()
            if isinstance(value, dict) and value.get("package") == INSTALLER
        }
        checked = []
        for path in sorted([*ROOT.glob("firmware/*/Cargo.toml"), *ROOT.glob("examples/**/Cargo.toml")]):
            manifest = read(path)
            services = manifest.get("features", {}).get("services")
            if services is None:
                continue
            tables = [manifest, *manifest.get("target", {}).values()]
            dependencies = {name for table in tables for name in table.get("dependencies", {})}
            for name in aliases & dependencies:
                checked.append(path)
                accepted = {f"{name}/package-services", f"{name}?/package-services"}
                self.assertTrue(
                    accepted & set(services),
                    f"{path.relative_to(ROOT)}: `services` must enable `{name}?/package-services`",
                )
        self.assertTrue(checked, "no crate with packaged services and an installer was found")


if __name__ == "__main__":
    unittest.main()
