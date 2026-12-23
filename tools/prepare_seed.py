#!/usr/bin/env python3
"""Prepare a seed profile's bundles from pinned, released .xpk archives.

The JSON lockfile pins each application by identity, version and SHA-256, and
either an HTTPS `url` or a local `archive` path (relative to the lockfile).
Each entry for a released archive pins its own `publisher_key` in the
canonical `<suite>:<base64>` text form of the package registry, for example
`ed25519+slh-dsa-sha2-128s:...`. The tool verifies the digest, identity, Xila
version compatibility and signature,
then extracts the complete bundle to <output>/<package-id>/ for
`fs_image --bundles-dir`. Local test archives can omit the publisher key.

Each entry for a released archive also names the `repository` that holds the
package and the `key_generation` of its registry entry. The tool writes them
to <output>/origins/<package-id>.json, the record that the package installer
keeps for an installed package.
"""
import argparse
import http.client
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time
import urllib.request

ROOT = Path(__file__).resolve().parent.parent
PROFILES = ("native", "browser", "wt32-sc01", "wt32-sc01-plus", "wt32-sc01-plus-clock")
SAFE = re.compile(r"^[a-z][a-z0-9_]*$")
SHA256 = re.compile(r"^[0-9a-f]{64}$")
# Only the shape: xila-prepare-applications decodes the suite and exact length.
PUBLIC_KEY = re.compile(r"^[a-z0-9+-]+:[A-Za-z0-9+/]+={0,2}$")
# Directory of the origin records. No package identifier can have this name,
# because an identifier contains a dot.
ORIGINS = "origins"
# Seconds between two attempts of a download. GitHub sometimes refuses a
# download with 403 for a short time.
RETRY_DELAYS = (1, 2, 4, 8, 16)


def fetch(item: dict, lockfile: Path, destination: Path) -> Path:
    if "archive" in item:
        return (lockfile.parent / item["archive"]).resolve(strict=True)
    url = item["url"]
    if not url.startswith("https://"):
        raise ValueError(f"refusing non-HTTPS bundle URL: {url}")
    for delay in (*RETRY_DELAYS, None):
        try:
            with urllib.request.urlopen(url, timeout=60) as response, destination.open("wb") as output:
                shutil.copyfileobj(response, output)
            return destination
        except (OSError, http.client.HTTPException):
            if delay is None:
                raise
            time.sleep(delay)


def prepare(profile: str, lockfile: Path, output: Path, tool: Path) -> None:
    if profile not in PROFILES:
        raise ValueError(f"profile must be one of {', '.join(PROFILES)}")
    names = (ROOT / "tools/fs_image/profiles" / f"{profile}.txt").read_text().splitlines()
    names = [name for name in names if name]
    if len(names) != len(set(names)) or any(not SAFE.fullmatch(name) for name in names):
        raise ValueError("invalid seed profile")
    lock = json.loads(lockfile.read_text())
    applications = lock["applications"]
    if not output.parent.is_dir():
        raise ValueError("output parent directory does not exist")
    with tempfile.TemporaryDirectory(prefix=".xila-seed-bundles-", dir=output.parent) as stage:
        stage = Path(stage)
        origins = stage / ORIGINS
        origins.mkdir()
        for name in names:
            item = applications[name]
            identifier = "dev.xila." + name.replace("_", "-")
            if item["name"] != identifier:
                raise ValueError(f"incorrect package identity for {name}")
            if not SHA256.fullmatch(item["sha256"]):
                raise ValueError(f"invalid pinned checksum for {name}")
            verification = []
            if "publisher_key" in item:
                key = item["publisher_key"]
                if not isinstance(key, str) or not PUBLIC_KEY.fullmatch(key):
                    raise ValueError(f"publisher_key must be <suite>:<base64> for {name}")
                verification = [key]
                if "archive" not in item or "repository" in item:
                    repository, generation = item["repository"], item["key_generation"]
                    if not isinstance(repository, str) or type(generation) is not int:
                        raise ValueError(f"repository must be text and key_generation an integer for {name}")
                    verification += [repository, str(generation), str(origins / f"{identifier}.json")]
            elif "archive" not in item or "url" in item:
                raise ValueError(f"missing publisher_key for {name}")
            archive = fetch(item, lockfile, stage / f"{identifier}.xpk")
            subprocess.run([str(tool.resolve(strict=True)), str(archive), item["sha256"], item["name"],
                            item["version"], str(stage / identifier), *verification], check=True)
        # Creating the output directory first refuses to replace any existing files.
        output.mkdir()
        try:
            for name in names:
                identifier = "dev.xila." + name.replace("_", "-")
                (stage / identifier).rename(output / identifier)
            origins.rename(output / ORIGINS)
        except Exception:
            shutil.rmtree(output)
            raise


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", choices=PROFILES, required=True)
    parser.add_argument("--lockfile", type=Path, default=ROOT / "tools/fs_image/profiles/bundles.lock.json")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--tool", type=Path, required=True)
    args = parser.parse_args()
    try:
        prepare(args.profile, args.lockfile, args.output, args.tool)
    except (ValueError, KeyError, OSError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
