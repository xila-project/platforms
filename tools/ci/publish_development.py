"""Publish the combined board bundle as an immutable development pre-release."""

import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
from datetime import datetime, timezone

REPOSITORY = "xila-project/platforms"
BOARDS = ("nano-33-ble", "wt32-sc01", "wt32-sc01-plus")
ESPRESSIF_BOARDS = ("wt32-sc01", "wt32-sc01-plus")
COMMIT_PATTERN = re.compile(r"[0-9a-f]{40}")


def board_file_names():
    """The 17 file names of the combined board bundle (README, "Board release files")."""
    names = set()
    for board in BOARDS:
        names |= {
            f"{board}.bin",
            f"{board}-storage.img",
            f"{board}-layout.toml",
            f"{board}-install.json",
            f"{board}-update.json",
        }
    for board in ESPRESSIF_BOARDS:
        names.add(f"{board}-bootloader.bin")
    return names


def development_tag(commit, now=None):
    """The pre-release tag of a commit: development-<UTC date>-<short commit>."""
    if not COMMIT_PATTERN.fullmatch(commit):
        raise ValueError(f"invalid commit {commit!r}: expected 40 hexadecimal characters")
    moment = now or datetime.now(timezone.utc)
    return f"development-{moment:%Y-%m-%d}-{commit[:10]}"


def github(*arguments):
    return subprocess.check_output(["gh", *arguments], text=True).strip()


def release_exists(tag):
    result = subprocess.run(
        ["gh", "release", "view", tag, "--repo", REPOSITORY],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    return result.returncode == 0


def tag_exists(tag):
    output = subprocess.run(
        ["git", "ls-remote", "--exit-code", "origin", f"refs/tags/{tag}"],
        text=True, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
    )
    return output.returncode == 0


def release_notes(tag, commit):
    return (
        f"Development build of the Platforms commit "
        f"[`{commit[:10]}`](https://github.com/{REPOSITORY}/commit/{commit}).\n\n"
        "The `Development board release` workflow built the board bundles of that commit "
        "with the same `release:*` tasks as CI and published them here. This pre-release "
        "is immutable: it is never edited, retagged or deleted. A rerun for the same commit "
        "on the same UTC day fails, because the tag already exists.\n\n"
        "The Xila website pins one tag of this form and copies these files at build time, "
        "because GitHub release downloads send no CORS headers. Each manifest lists the "
        "SHA-256 digest of every image it references.\n"
    )


def check_bundle(directory):
    found = {path.name for path in Path(directory).iterdir() if path.is_file()}
    expected = board_file_names()
    missing = sorted(expected - found)
    extra = sorted(found - expected)
    if missing or extra:
        raise ValueError(
            f"{directory} does not hold the board bundle: "
            f"missing {missing or 'none'}, unexpected {extra or 'none'}"
        )
    return sorted(found)


def publish(commit, directory):
    files = check_bundle(directory)
    tag = development_tag(commit)
    if release_exists(tag) or tag_exists(tag):
        raise ValueError(
            f"the tag {tag} already exists: development pre-releases are immutable"
        )
    notes = Path(directory).parent / f"{tag}-notes.md"
    notes.write_text(release_notes(tag, commit))
    try:
        github(
            "release", "create", tag, "--repo", REPOSITORY, "--target", commit,
            "--prerelease", "--title", tag, "--notes-file", str(notes),
            *[str(Path(directory) / name) for name in files],
        )
    finally:
        notes.unlink(missing_ok=True)
    release = json.loads(github(
        "release", "view", tag, "--repo", REPOSITORY,
        "--json", "isPrerelease,assets", "--jq", ".",
    ))
    uploaded = sorted(asset["name"] for asset in release["assets"])
    if uploaded != files or not release["isPrerelease"]:
        raise ValueError(f"the pre-release {tag} does not hold the board bundle")
    return tag


def main():
    try:
        commit = os.environ["XILA_DEVELOPMENT_COMMIT"]
        directory = os.environ["XILA_DEVELOPMENT_DIRECTORY"]
        tag = publish(commit, directory)
        print(f"published {REPOSITORY} pre-release {tag}")
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from error


if __name__ == "__main__":
    main()
