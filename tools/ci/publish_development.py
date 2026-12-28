"""Publish the combined board bundle as an immutable development pre-release."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
from datetime import datetime, timezone

REPOSITORY = "xila-project/platforms"
ESPRESSIF_BOARDS = (
    "esp32-c3-generic",
    "esp32-c6-generic",
    "esp32-generic",
    "esp32-s3-generic",
    "wt32-sc01",
    "wt32-sc01-plus",
)
BOARDS = ("nano-33-ble", *ESPRESSIF_BOARDS)
# The digest list of the pre-release, in the format of `sha256sum`.
CHECKSUM_FILE = "SHA256SUMS"
# The record for all boards of the release (decision 0119).
RELEASE_RECORD = "release.json"
COMMIT_PATTERN = re.compile(r"[0-9a-f]{40}")


def board_file_names():
    """The 62 file names of the combined board bundle (README, "Board release files")."""
    names = set()
    for board in BOARDS:
        names |= {
            f"{board}.bin",
            f"{board}.elf",
            f"{board}-storage.img",
            f"{board}-layout.toml",
            f"{board}-install.json",
            f"{board}-update.json",
            f"{board}.cdx.json",
            f"{board}.licenses.txt",
        }
    for board in ESPRESSIF_BOARDS:
        names.add(f"{board}-bootloader.bin")
    return names


def bundle_file_names():
    """The files of the boards and the release record."""
    return board_file_names() | {RELEASE_RECORD}


def development_tag(commit, now=None):
    """The pre-release tag of a commit: development-<UTC date>-<short commit>."""
    if not COMMIT_PATTERN.fullmatch(commit):
        raise ValueError(f"invalid commit {commit!r}: expected 40 hexadecimal characters")
    moment = now or datetime.now(timezone.utc)
    return f"development-{moment:%Y-%m-%d}-{commit[:10]}"


def github(*arguments):
    return subprocess.check_output(["gh", *arguments], text=True).strip()


def release_exists(tag):
    """Whether the release of the tag exists.

    Only a clear HTTP 404 counts as absent. Any other error raises, so the
    immutability guard below never fails open. The REST call is used instead
    of `gh release view`, which reports a missing release as "release not
    found" without the HTTP status.
    """
    result = subprocess.run(
        ["gh", "api", f"repos/{REPOSITORY}/releases/tags/{tag}"],
        text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    )
    if result.returncode == 0:
        return True
    if "HTTP 404" in result.stdout:
        return False
    raise RuntimeError(
        f"cannot tell whether the release {tag} exists: {result.stdout.strip()}"
    )


def tag_exists(tag):
    """Whether the tag exists.

    Only the exit code 2 of `git ls-remote --exit-code` (no matching ref)
    counts as absent. Any other exit code raises, so the immutability guard
    below never fails open.
    """
    result = subprocess.run(
        ["git", "ls-remote", "--exit-code", "origin", f"refs/tags/{tag}"],
        text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    )
    if result.returncode == 0:
        return True
    if result.returncode == 2:
        return False
    raise RuntimeError(
        f"cannot tell whether the tag {tag} exists: {result.stdout.strip()}"
    )


def release_notes(tag, commit):
    return (
        f"Development build of the Platforms commit "
        f"[`{commit[:10]}`](https://github.com/{REPOSITORY}/commit/{commit}).\n\n"
        "The `Development board release` workflow built the board bundles of that commit "
        "with the same `release:*` tasks as CI and published them here. The WT32-SC01 Plus "
        "bundle also contains verified HTTPS: it uses the development trust store publisher "
        "key and the signed trust anchors of `trust/` (decision 0081), so the package "
        "installer can download from the official registry. This pre-release "
        "is immutable: it is never edited, retagged or deleted. A rerun for the same commit "
        "on the same UTC day fails, because the tag already exists.\n\n"
        "The Xila website pins one tag of this form and copies these files at build time, "
        "because GitHub release downloads send no CORS headers. Each manifest lists the "
        "SHA-256 digest of every image it references.\n\n"
        "Each `<board>.elf` file is the firmware of that board with its debug information. "
        "A crash report names it by its SHA-256 digest, and it gives the source line of "
        "each address of a panic message. It is not for installation.\n\n"
        "Each `<board>.cdx.json` file is a CycloneDX component inventory of the images of "
        "that board. Each `<board>.licenses.txt` file holds the license and notice texts "
        "of those components, from their sources or their upstream projects, and names the "
        "components without one.\n\n"
        f"`{RELEASE_RECORD}` holds the number of the storage formats of all boards of this "
        "pre-release. A firmware can read the storage of another release if both releases have "
        "the same `storage-format`. An equal number is not sufficient for a firmware update: "
        "the partition layout must fit too. If the numbers are different, the firmware of one "
        "release cannot read the storage of the other one. Xila can then fail to start after a "
        "firmware update, so do a full installation. A release without this file has an unknown "
        "number. Do not assume that its storage is compatible.\n\n"
        f"`{CHECKSUM_FILE}` holds the SHA-256 digest of every other file.\n"
    )


def checksums(directory, files):
    """The digest list of the bundle files."""
    lines = []
    for name in files:
        with (Path(directory) / name).open("rb") as stream:
            lines.append(f"{hashlib.file_digest(stream, 'sha256').hexdigest()}  {name}\n")
    return "".join(lines)


def check_bundle(directory):
    found = {path.name for path in Path(directory).iterdir() if path.is_file()}
    expected = bundle_file_names()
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
    # Outside the bundle directory, which holds exactly the bundle files.
    digests = Path(directory).parent / CHECKSUM_FILE
    digests.write_text(checksums(directory, files))
    try:
        github(
            "release", "create", tag, "--repo", REPOSITORY, "--target", commit,
            "--prerelease", "--title", tag, "--notes-file", str(notes),
            *[str(Path(directory) / name) for name in files], str(digests),
        )
    finally:
        notes.unlink(missing_ok=True)
        digests.unlink(missing_ok=True)
    release = json.loads(github(
        "release", "view", tag, "--repo", REPOSITORY,
        "--json", "isPrerelease,assets", "--jq", ".",
    ))
    uploaded = sorted(asset["name"] for asset in release["assets"])
    if uploaded != sorted([*files, CHECKSUM_FILE]) or not release["isPrerelease"]:
        raise ValueError(f"the pre-release {tag} does not hold the board bundle")
    return tag


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--target", required=True,
        help="the Platforms commit the published bundle was built from",
    )
    parser.add_argument(
        "--directory", required=True,
        help="the directory that holds the combined board bundle",
    )
    arguments = parser.parse_args()
    try:
        tag = publish(arguments.target, arguments.directory)
        print(f"published {REPOSITORY} pre-release {tag}")
    except (OSError, ValueError, KeyError, RuntimeError,
            subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from error


if __name__ == "__main__":
    main()
