#!/usr/bin/env python3
"""Exercise the package-manager-to-seed pipeline with already built guests.

Packages each guest like Applications' release workflow, extracts the
archives through prepare_seed.py, and checks that the resulting images equal
those built from locally bundled guests (tools/bundle_applications.sh).
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

PLATFORMS = Path(__file__).resolve().parents[2]
APPS = ("calculator", "clock", "dashboard", "digits", "hardware_lab", "pixel_painter", "serpent", "story_writer", "synth", "text_editor", "tile_merge", "weather")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("applications", "wasm-dir", "builder", "preparer", "fs-image"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="xila-package-seed-check-") as directory:
        root = Path(directory)
        lock = {"applications": {}}
        for app in APPS:
            manifest = json.loads((args.applications / f"packaging/{app}.json").read_text())
            package = manifest["name"]
            version = manifest["version"]
            filename = f"{package}-{version}-wasm32-wasip1.xpk"
            # The same steps as Applications' release workflow: stage the guest
            # with its shortcuts and data files, then build, verify and archive.
            stage = root / f"{app}-stage"
            subprocess.run([
                "python3", str(args.applications / "tools/ci/stage_package.py"),
                "--application", app, "--wasm-directory", str(args.wasm_dir), "--output", str(stage),
            ], check=True)
            bundle = root / "packages" / f"{filename.removesuffix('.xpk')}.app"
            (root / "packages").mkdir(exist_ok=True)
            subprocess.run([str(args.builder), "bundle", "build", str(stage), str(bundle)], check=True)
            subprocess.run([str(args.builder), "bundle", "verify", str(bundle)], check=True)
            archive = root / "packages" / filename
            subprocess.run([str(args.builder), "bundle", "archive", str(bundle), str(archive)], check=True)
            checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
            lock["applications"][app] = {"name": package, "version": version,
                                         "archive": f"packages/{filename}", "sha256": checksum}
        lockfile = root / "bundles.lock.json"
        lockfile.write_text(json.dumps(lock))
        direct = root / "direct-bundles"
        subprocess.run(["bash", str(PLATFORMS / "tools/bundle_applications.sh"), str(args.applications),
                        str(args.wasm_dir), str(direct)], check=True,
                       env=dict(os.environ, XILA_PACKAGE=str(args.builder)))
        for profile, bundle in (("native", "native"), ("browser", "wasm")):
            packaged = root / f"{profile}-bundles"
            subprocess.run(["python3", str(PLATFORMS / "tools/prepare_seed.py"), "--profile", profile,
                            "--lockfile", str(lockfile), "--output", str(packaged),
                            "--tool", str(args.preparer)], check=True)
            for suffix, bundles in (("packaged", packaged), ("direct", direct)):
                subprocess.run([str(args.fs_image), str(root / f"{profile}-{suffix}.img"), "16777216",
                                "--bundle", bundle, "--bundles-dir", str(bundles)], check=True)
            if (root / f"{profile}-packaged.img").read_bytes() != (root / f"{profile}-direct.img").read_bytes():
                raise SystemExit(f"{profile}: packaged and locally bundled seed images differ")
        bad = json.loads(lockfile.read_text())
        digest = bad["applications"]["calculator"]["sha256"]
        bad["applications"]["calculator"]["sha256"] = ("0" if digest[0] != "0" else "1") + digest[1:]
        (root / "bad.json").write_text(json.dumps(bad))
        result = subprocess.run(["python3", str(PLATFORMS / "tools/prepare_seed.py"), "--profile", "native",
                                 "--lockfile", str(root / "bad.json"), "--output", str(root / "invalid"),
                                 "--tool", str(args.preparer)])
        if result.returncode == 0 or (root / "invalid").exists():
            raise SystemExit("invalid checksum was not rejected cleanly")


if __name__ == "__main__":
    main()
