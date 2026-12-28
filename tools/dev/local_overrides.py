#!/usr/bin/env python3
"""Write Cargo source patches for adjacent Core, Platforms and other Xila checkouts."""
import argparse
import json
from pathlib import Path
import tomllib


def packages(root, roots):
    for relative in roots:
        base = root / relative
        for manifest in sorted(base.rglob("Cargo.toml")):
            if any(part in {"target", "tests", "node_modules"} for part in manifest.relative_to(root).parts):
                continue
            if relative == "libraries" and manifest.parent.name == "testing":
                continue
            package = tomllib.loads(manifest.read_text()).get("package")
            if package:
                yield package["name"], manifest.parent.resolve()


def registry_patches(roots, local):
    """Return the local path of each crate that a manifest takes from a Xila
    repository through `[patch.crates-io]`. A patch of the repository address
    does not apply to these crates."""
    patches = {}
    for root in roots:
        manifest = tomllib.loads((root / "Cargo.toml").read_text())
        for name, source in manifest.get("patch", {}).get("crates-io", {}).items():
            path = local.get(source.get("git"), {}).get(name)
            if path:
                patches[name] = path
    return patches


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--core", type=Path, required=True)
    parser.add_argument("--platforms", type=Path, required=True)
    parser.add_argument("--applications", type=Path, required=True)
    parser.add_argument("--package-manager", type=Path)
    parser.add_argument("--tools", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    sections = {
        "https://github.com/xila-project/core": (args.core, ["core", "devices", "drivers", "libraries", "subsystems"]),
        "https://github.com/xila-project/platforms": (args.platforms, ["drivers"]),
        "https://github.com/xila-project/applications": (args.applications, ["executables"]),
        **({"https://github.com/xila-project/package_manager": (args.package_manager, ["crates"])} if args.package_manager else {}),
        **({"https://github.com/xila-project/tools": (args.tools, ["crates"])} if args.tools else {}),
    }
    patches = {}
    for url, (root, roots) in sections.items():
        patches[url] = {}
        for name, path in packages(root.resolve(), roots):
            if name in patches[url]:
                raise ValueError(f"duplicate local package {name}")
            patches[url][name] = path
    patches["crates-io"] = registry_patches([root for root, _ in sections.values()], patches)
    lines = []
    for source, crates in patches.items():
        lines.append(f"[patch.{json.dumps(source)}]")
        lines += [f"{json.dumps(name)} = {{ path = {json.dumps(str(path))} }}" for name, path in crates.items()]
        lines.append("")
    args.output.write_text("\n".join(lines))


if __name__ == "__main__":
    main()
