"""Write the desktop archive of this computer: Windows, macOS or Linux.

    desktop_archive.py PROGRAM SEED_IMAGE OUTPUT_DIRECTORY

The archive holds the program, the seed image, the license texts and a text
file that tells how to start Xila. The script prints the path of the archive.
"""
import json
import os
from pathlib import Path
import platform
import shutil
import sys

import inventory
import license_texts

SYSTEMS = {"win32": ("windows", "Windows"), "darwin": ("macos", "macOS"), "linux": ("linux", "Linux")}
START = {
    "win32": """Open native_example.exe, or type this command in a terminal in this directory:

    native_example.exe

This program has no signature. If Windows shows "Windows protected your PC",
select "More info", then "Run anyway".
""",
    "darwin": """Open start.command, or type this command in a terminal in this directory:

    ./native_example

This program has no signature. macOS blocks the files that a browser downloads.
To start Xila, open System Settings, Privacy & Security, then select "Open
Anyway". You can also type this command one time in this directory:

    xattr -dr com.apple.quarantine .
""",
    "linux": """Type this command in a terminal in this directory:

    ./native_example
""",
}
TEXT = """Xila for {system} ({architecture})

{start}
The first start makes the file drive.img from seed.img. This file keeps your
account and your files. Xila then asks for a user name and a password.

For the text interface, add the option --terminal. For the other options, add
the option --help.
{network}
LICENSE.txt is the license of Xila. THIRD-PARTY-LICENSES.txt holds the license
texts of the other components.
"""


def licenses(name, root):
    """The license texts of the packages and bundles that the archive holds."""
    # Continuous integration forces colors, which this script cannot read.
    environment = os.environ | {"CARGO_TERM_COLOR": "never"}
    information = inventory.run(["rustc", "-vV"])
    target = next(line for line in information.splitlines() if line.startswith("host: "))[6:]
    # The Cargo wrapper of continuous integration uses `env`. On Windows, that
    # program changes the braces of the format below. Use Cargo itself.
    cargo = str(Path(inventory.run(["rustc", "--print", "sysroot"]).strip()) / "bin/cargo")
    cargo += ".exe" if sys.platform == "win32" else ""
    tree = inventory.run([
        cargo, "tree", "--locked", "--package", "xila-native-example", "--target", target,
        "--edges", "normal,no-proc-macro", "--prefix", "depth", "--format", "{p}|{f}",
    ], environment)
    _, packages, _ = inventory.parse_tree(tree)
    metadata = json.loads(inventory.run([
        cargo, "metadata", "--locked", "--format-version", "1", "--filter-platform", target,
    ], environment))
    declared = {
        (item["name"], item["version"], inventory.commit_of(item["source"])): item["license"]
        for item in metadata["packages"]
    }
    native = {}
    for key in packages:
        if key[0] in inventory.NATIVE_LIBRARIES:
            library = inventory.NATIVE_LIBRARIES[key[0]][0]
            native[key] = {"name": library, "version": f"of {key[0]} {key[1]}", "bom-ref": library}
    applications = inventory.profile_components("native", root)
    standard_library = inventory.standard_library(information, "stable")
    components = [
        {
            "name": key[0], "version": key[1], "bom-ref": inventory.package_reference(key),
            "licenses": [{"expression": declared[key]}],
        }
        for key in packages
    ] + [*native.values(), standard_library, *applications]
    system_root = Path(inventory.run(["rustc", "--print", "sysroot"]).strip())
    texts = inventory.component_texts(
        metadata, packages, inventory.package_directories(metadata, packages), native,
        applications, system_root, root,
    )
    without_file = [
        item["name"] for item in components
        if item["bom-ref"].startswith("cargo:") and not texts[item["bom-ref"]][1]
    ]
    exceptions = license_texts.EXCEPTIONS | {
        "The published package holds no license file.": without_file,
    }
    commit = inventory.run(["git", "rev-parse", "HEAD"]).strip()
    return license_texts.render(name, commit, components, texts, exceptions, inventory=False)


def main():
    program, seed, output = (Path(value) for value in sys.argv[1:])
    root = Path.cwd()
    identifier, system = SYSTEMS[sys.platform]
    architecture = {"amd64": "x86-64", "x86_64": "x86-64", "arm64": "arm64", "aarch64": "arm64"}[
        platform.machine().lower()
    ]
    name = f"xila-{identifier}-{architecture}"
    directory = output / name
    directory.mkdir(parents=True)
    shutil.copy(program, directory)
    shutil.copy(seed, directory / "seed.img")
    shutil.copy(root / "LICENSE", directory / "LICENSE.txt")
    network = "" if identifier == "linux" else (
        "\nClose the window of Xila before you end the session or stop the computer.\n"
        "If you do not, data of open files can be lost.\n"
        f"\nThis version has no network on {system}.\n"
    )
    text = TEXT.format(
        system=system, architecture=architecture, start=START[sys.platform], network=network
    )
    (directory / "README.txt").write_text(text, encoding="utf-8")
    (directory / "THIRD-PARTY-LICENSES.txt").write_text(licenses(name, root), encoding="utf-8")
    if sys.platform == "darwin":
        # Finder starts a program in the home directory of the user.
        start = directory / "start.command"
        start.write_text('#!/bin/sh\ncd "$(dirname "$0")" && exec ./native_example "$@"\n')
        start.chmod(0o755)
    # A tar archive keeps the permission to start the program.
    archive = shutil.make_archive(
        str(directory), "zip" if sys.platform == "win32" else "gztar", output, name
    )
    print(f"{archive}: {Path(archive).stat().st_size} bytes")


if __name__ == "__main__":
    main()
