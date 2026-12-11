#!/usr/bin/env python3
"""Map the local source directories of a firmware build to short names.

Panic locations hold source paths. Without a mapping, the paths cost flash
memory and put the home directory of the person who builds into the image. This
script is the one list of mappings of this repository, for the Rust and the C
compiler. See xila-project/workspace#59.

Run it from the repository root. The mappings come from `cargo metadata`, so
that a dependency keeps a short and stable name. The scope of the Rust flags is
`macro`: debug information keeps the real paths for `addr2line` and GDB.
"""

import argparse
import json
import os
import pathlib
import re
import subprocess


def run(*command, **environment):
    return subprocess.run(
        command,
        check=True,
        stdout=subprocess.PIPE,
        text=True,
        env={**os.environ, **environment},
    ).stdout


def mappings(compiler, target, target_directory, build_std):
    """Return (directory, name) pairs. The compilers use the last match."""
    workspace = pathlib.Path.cwd()
    cargo_home = pathlib.Path(
        os.environ.get("CARGO_HOME") or pathlib.Path.home() / ".cargo"
    ).absolute()
    sysroot = pathlib.Path(run(compiler, "--print", "sysroot").strip())

    # `build-std` compiles the standard library from `rust-src`. The prebuilt
    # library already holds `/rustc/<commit>`, so use the same name for it.
    standard_library = "/rustc"
    if not build_std:
        version = run(compiler, "--version", "--verbose")
        standard_library += "/" + re.search(r"^commit-hash: (\w+)", version, re.M)[1]

    pairs = {
        sysroot / "lib/rustlib/src/rust": standard_library,
        cargo_home: "/cargo",
        pathlib.Path(target_directory).resolve(): "/cargo/build-dir",
        workspace: ".",
    }

    metadata = json.loads(
        run(
            "cargo", "metadata", "--format-version", "1", "--locked",
            "--filter-platform", target,
            RUSTC=compiler,
        )
    )
    registries = cargo_home / "registry/src"
    checkouts = cargo_home / "git/checkouts"
    for package in metadata["packages"]:
        directory = pathlib.Path(package["manifest_path"]).parent
        if directory.is_relative_to(registries):
            # `<index>/<name>-<version>/...` becomes `<name>-<version>/...`.
            index = directory.relative_to(registries).parts[0]
            pairs[registries / index] = ""
        elif directory.is_relative_to(checkouts):
            # `<repository>-<hash>/<revision>` becomes `<repository>/<revision>`.
            checkout = directory.relative_to(checkouts).parts[0]
            pairs[checkouts / checkout] = checkout.rsplit("-", 1)[0]
        elif package["source"] is None and not directory.is_relative_to(workspace):
            # A local override outside this repository.
            pairs[directory] = f"{package['name']}-{package['version']}"

    return sorted(
        ((str(directory), name) for directory, name in pairs.items()),
        key=lambda pair: len(pair[0]),
    )


def rust_flags(pairs):
    flags = [f"--remap-path-prefix={directory}={name}" for directory, name in pairs]
    return [*flags, "--remap-path-scope=macro"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("format", choices=("c", "encoded", "config"))
    parser.add_argument("target")
    parser.add_argument("--compiler", default="rustc", help="the rustc of the build")
    parser.add_argument(
        "--target-directory",
        default=os.environ.get("CARGO_TARGET_DIR") or "target",
    )
    parser.add_argument("--build-std", action="store_true")
    arguments = parser.parse_args()
    pairs = mappings(
        arguments.compiler,
        arguments.target,
        arguments.target_directory,
        arguments.build_std,
    )
    if arguments.format == "c":
        # One `directory=name` line for each `-ffile-prefix-map` flag.
        print("\n".join(f"{directory}={name}" for directory, name in pairs))
    elif arguments.format == "encoded":
        # For `CARGO_ENCODED_RUSTFLAGS`.
        print("\x1f".join(rust_flags(pairs)))
    else:
        # For `cargo --config`. Cargo appends the array to the target flags.
        flags = json.dumps(rust_flags(pairs), ensure_ascii=False)
        print(f"target.{arguments.target}.rustflags={flags}")


if __name__ == "__main__":
    main()
