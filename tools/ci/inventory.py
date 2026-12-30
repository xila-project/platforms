"""Write the component inventory (CycloneDX) of one released board image.

The firmware build records its toolchain, target, package and Cargo arguments
in target/build-record/BOARD. Cargo resolves the packages of that build.
cargo-cyclonedx describes them. It resolves features across the whole
workspace, so its own list holds packages that the image does not contain.
The script adds the native libraries, the Rust standard library, the
bootloader and the application bundles of the storage image. It also writes
the license and notice texts of the same components
(documentation/decisions/0082).
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import uuid

import license_texts

REPOSITORY = "https://github.com/xila-project/platforms"
# The boards whose storage image holds application bundles, and the seed
# profile of their image task.
APPLICATION_PROFILES = {"wt32-sc01": "wt32-sc01", "wt32-sc01-plus": "wt32-sc01-plus"}
# Basename of the files that cargo-cyclonedx writes next to every workspace
# manifest.
TEMPORARY_NAME = ".xila-inventory"
NATIVE_SUFFIXES = {".a", ".c", ".cc", ".cpp", ".s", ".S"}
# Packages whose native code has no version other than the version of the
# package: Espressif ROM and radio libraries, a C formatting function and the
# Rust interface of the WebAssembly runtime, whose C code `wamr-sys` builds.
# The Linux desktop program also has a C file of the Wayland library, and two
# packages with test tools in C that no build compiles.
PART_OF_PACKAGE = re.compile(
    r"esp-rom-sys|esp-wifi-sys-\w+|tinyrlibc|wamr-rust-sdk"
    r"|ttf-parser|wayland-backend|wayland-protocols-plasma"
)
TREE_LINE = re.compile(
    r"(?P<depth>\d+)(?P<name>\S+) v(?P<version>\S+)(?: \((?P<source>[^)]*)\))?"
    r"\|(?P<features>\S*)(?: \(\*\))?"
)


def header_version(path, names):
    """The version that the C macros or CMake variables `names` of a file give."""
    text = path.read_text()
    parts = []
    for name in names:
        match = re.search(rf"^\s*#define\s+{name}\s+(\d+)", text, re.MULTILINE)
        if not match:
            raise ValueError(f"{path}: no version macro {name}")
        parts.append(match[1])
    return ".".join(parts)


def littlefs_source(features):
    return "littlefs-patched" if "unstable-littlefs-patched" in features else "littlefs"


def littlefs_version(directory, features):
    path = directory / littlefs_source(features) / "lfs.h"
    match = re.search(r"^#define LFS_VERSION (0x[0-9a-f]{8})", path.read_text(), re.MULTILINE)
    if not match:
        raise ValueError(f"{path}: no LFS_VERSION")
    version = int(match[1], 16)
    return f"{version >> 16}.{version & 0xffff}"


def lvgl_version(directory, _features):
    return header_version(
        directory / "lvgl" / "include" / "lvgl" / "lv_version.h",
        ("LVGL_VERSION_MAJOR", "LVGL_VERSION_MINOR", "LVGL_VERSION_PATCH"),
    )


def wamr_version(directory, _features):
    return header_version(
        directory / "wasm-micro-runtime" / "core" / "version.h",
        ("WAMR_VERSION_MAJOR", "WAMR_VERSION_MINOR", "WAMR_VERSION_PATCH"),
    )


def micropython_version(directory, _features):
    return header_version(
        directory / "micropython" / "py" / "mpconfig.h",
        ("MICROPY_VERSION_MAJOR", "MICROPY_VERSION_MINOR", "MICROPY_VERSION_MICRO"),
    )


# Package: library name, package URL without the version, tag form and the
# function that reads the version from the sources of the package.
NATIVE_LIBRARIES = {
    "littlefs2-sys": ("littlefs", "pkg:github/littlefs-project/littlefs", "v{}", littlefs_version),
    "lvgl-rust-sys": ("lvgl", "pkg:github/lvgl/lvgl", "v{}", lvgl_version),
    "micropython-sys": (
        "micropython", "pkg:github/micropython/micropython", "v{}", micropython_version,
    ),
    "wamr-sys": (
        "wasm-micro-runtime", "pkg:github/bytecodealliance/wasm-micro-runtime",
        "WAMR-{}", wamr_version,
    ),
}


def read_record(path):
    """The toolchain, target, package and Cargo arguments of a firmware build."""
    if not path.is_file():
        raise ValueError(f"{path} is missing: build the firmware of the board first")
    toolchain, target, package, *arguments = path.read_text().splitlines()
    return toolchain, target, package, arguments


def feature_arguments(arguments):
    """The arguments of a Cargo command that select features."""
    selected = []
    remaining = iter(arguments)
    for argument in remaining:
        if argument in ("--features", "-F"):
            selected += ["--features", next(remaining)]
        elif argument.startswith("--features="):
            selected += ["--features", argument.partition("=")[2]]
        elif argument in ("--all-features", "--no-default-features"):
            selected.append(argument)
    return selected


def commit_of(source):
    """The short commit of a Git package source, or an empty string."""
    _, _, commit = (source or "").partition("#")
    return commit[:8]


def parse_tree(text):
    """Parse `cargo tree --prefix depth -f '{p}|{f}'`.

    Return the key of the root package, the packages by key (name, version,
    short commit) and the direct dependencies of each key.
    """
    packages, edges, stack = {}, {}, []
    for line in text.splitlines():
        match = TREE_LINE.fullmatch(line)
        if not match:
            raise ValueError(f"unexpected line of cargo tree: {line!r}")
        key = (match["name"], match["version"], commit_of(match["source"]))
        package = packages.setdefault(key, {"source": match["source"], "features": set()})
        package["features"].update(filter(None, match["features"].split(",")))
        del stack[int(match["depth"]):]
        edges.setdefault(key, set())
        if stack:
            edges[stack[-1]].add(key)
        stack.append(key)
    if not packages:
        raise ValueError("cargo tree listed no package")
    return next(iter(packages)), packages, edges


def component_key(component):
    commit = re.search(r"vcs_url=git[^&#]*%40([0-9a-f]{40})", component.get("purl", ""))
    return component["name"], component["version"], commit[1][:8] if commit else ""


def select_components(packages, described):
    """The descriptions of cargo-cyclonedx for the packages of the build."""
    by_key = {}
    for component in described:
        by_key.setdefault(component_key(component), []).append(component)
    selected = {}
    for key in packages:
        matches = by_key.get(key, [])
        if len(matches) != 1:
            raise ValueError(f"cargo-cyclonedx gives {len(matches)} components for {key}")
        selected[key] = dict(matches[0])
    return selected


def package_reference(key):
    name, version, commit = key
    return f"cargo:{name}@{version}" + (f"#{commit}" if commit else "")


def has_native_code(directory):
    for _, directories, files in os.walk(directory):
        directories[:] = [
            name for name in directories if name not in ("examples", "target", "tests")
        ]
        if any(Path(name).suffix in NATIVE_SUFFIXES for name in files):
            return True
    return False


def native_components(packages, directories):
    """The native libraries, by the key of the package that builds them.

    A package with native code that this script does not know stops the
    release, so that a new native library cannot be left out.
    """
    components = {}
    for key, package in packages.items():
        name = key[0]
        source = package["source"]
        if name in NATIVE_LIBRARIES:
            library, purl, tag, read_version = NATIVE_LIBRARIES[name]
            version = read_version(directories[key], package["features"])
            components[key] = {
                "type": "library",
                "bom-ref": f"native:{library}@{version}",
                "name": library,
                "version": version,
                "purl": f"{purl}@{tag.format(version)}",
            }
            continue
        # A path or a Xila repository: the code of the project.
        first_party = source is not None and (
            source.startswith("/") or source.startswith("https://github.com/xila-project/")
        )
        if not first_party and not PART_OF_PACKAGE.fullmatch(name) \
                and has_native_code(directories[key]):
            raise ValueError(
                f"{name} {key[1]} has native code: add it to NATIVE_LIBRARIES or "
                "PART_OF_PACKAGE in tools/ci/inventory.py"
            )
    return components


def native_source(name, directory, features):
    """The directory of the C sources of a package of NATIVE_LIBRARIES."""
    sources = {
        "lvgl-rust-sys": "lvgl",
        "micropython-sys": "micropython",
        "wamr-sys": "wasm-micro-runtime",
    }
    return directory / (sources.get(name) or littlefs_source(features))


def component_texts(
    metadata, packages, directories, native, applications, system_root, root,
):
    """The license files of the source of each component, by `bom-ref`."""
    described = {
        (item["name"], item["version"], commit_of(item["source"])): item
        for item in metadata["packages"]
    }
    sources, excluded = {}, set()
    for key, component in native.items():
        library = native_source(key[0], directories[key], packages[key]["features"])
        sources[component["bom-ref"]] = license_texts.source_texts(library, library)
        # The texts of a library belong to it, not to a package around it.
        excluded.add(library)
        # The patched and the released LittleFS are beside each other.
        if key[0] == "littlefs2-sys":
            excluded |= {directories[key] / "littlefs", directories[key] / "littlefs-patched"}
    for key in packages:
        item, directory = described[key], directories[key]
        stop = license_texts.repository_root(directory, item["source"], root)
        sources[package_reference(key)] = license_texts.source_texts(
            directory, stop, item["license_file"], excluded,
        )
    sources["rust-standard-library"] = license_texts.standard_library_texts(system_root)
    for component in applications:
        sources[component["bom-ref"]] = license_texts.bundle_texts(component)
    return sources


def standard_library(version_output, toolchain):
    """The component of the Rust standard library, from `rustc -vV`."""
    fields = dict(
        line.split(": ", 1) for line in version_output.splitlines() if ": " in line
    )
    repository = "esp-rs/rust" if toolchain == "esp" else "rust-lang/rust"
    return {
        "type": "library",
        "bom-ref": "rust-standard-library",
        "name": "rust-standard-library",
        "version": fields["release"],
        "description": "core, alloc and compiler_builtins of the Rust toolchain of the build",
        "purl": f"pkg:github/{repository}@{fields['commit-hash']}",
    }


def file_digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def sha256_hash(digest):
    return [{"alg": "SHA-256", "content": digest}]


def bootloader_component(path):
    """The ESP-IDF bootloader, with the version that its image holds."""
    versions = set(re.findall(
        rb"\x00(v\d+\.\d+(?:\.\d+)?(?:-\d+-g[0-9a-f]+)?)\x00", path.read_bytes(),
    ))
    if len(versions) != 1:
        raise ValueError(f"{path}: expected one ESP-IDF version, found {sorted(versions)}")
    version = versions.pop().decode()
    # `git describe` form: the commit identifies a build between two tags.
    reference = version.rpartition("-g")[2] if "-g" in version else version
    return {
        "type": "firmware",
        "bom-ref": "bootloader",
        "name": "esp-idf-bootloader",
        "version": version,
        "purl": f"pkg:github/espressif/esp-idf@{reference}",
        "hashes": sha256_hash(file_digest(path)),
    }


def application_components(board, root, environment):
    """The application bundles that the image task seeds into the storage image."""
    profile = APPLICATION_PROFILES.get(board)
    if environment.get("XILA_BUNDLES_DIR"):
        raise ValueError("XILA_BUNDLES_DIR is set: the bundle lock does not describe the image")
    if environment.get("XILA_IMAGE_PROFILE") not in (None, "", profile):
        raise ValueError("XILA_IMAGE_PROFILE selects a profile that no release uses")
    return [] if profile is None else profile_components(profile, root)


def profile_components(profile, root):
    """The application bundles of a seed profile."""
    profiles = root / "tools/fs_image/profiles"
    applications = json.loads((profiles / "bundles.lock.json").read_text())["applications"]
    components = []
    for name in (profiles / f"{profile}.txt").read_text().split():
        entry = applications[name]
        components.append({
            "type": "application",
            "bom-ref": f"application:{entry['name']}@{entry['version']}",
            "name": entry["name"],
            "version": entry["version"],
            "purl": f"pkg:generic/{entry['name']}@{entry['version']}",
            "hashes": sha256_hash(entry["sha256"]),
            "externalReferences": [{"type": "distribution", "url": entry["url"]}],
        })
    return components


def compose(board, commit, timestamp, tool_metadata, root_key, components, edges,
            native, additional, images):
    """The CycloneDX document of a board image.

    `components` and `native` are keyed by package, `additional` holds the
    components that no package builds, and `images` the released image files.
    """
    references = {key: package_reference(key) for key in components}
    listed = []
    for key, component in sorted(components.items()):
        component = dict(component)
        component["bom-ref"] = references[key]
        # A local path says nothing to a reader: name the commit of this repository.
        if "download_url=file:" in component.get("purl", ""):
            component["purl"] = (
                f"pkg:cargo/{key[0]}@{key[1]}?vcs_url=git%2B{REPOSITORY}%40{commit}"
            )
        component.pop("scope", None)
        # A reader does not need the email addresses of the authors.
        if "authors" in component:
            component["authors"] = [
                {"name": author["name"]} for author in component["authors"] if "name" in author
            ]
        listed.append(component)
    listed += [native[key] for key in sorted(native)] + additional
    image_reference = f"image:{board}"
    dependencies = [{
        "ref": image_reference,
        "dependsOn": [references[root_key]] + [item["bom-ref"] for item in additional],
    }]
    for key in sorted(components):
        direct = [references[other] for other in sorted(edges[key])]
        if key in native:
            direct.append(native[key]["bom-ref"])
        dependencies.append({"ref": references[key], "dependsOn": direct})
    files = [
        {
            "type": "file",
            "bom-ref": f"file:{name}",
            "name": name,
            "hashes": sha256_hash(digest),
        }
        for name, digest in sorted(images.items())
    ]
    identity = f"{REPOSITORY}/{commit}/{board}/" + "/".join(
        digest for _, digest in sorted(images.items())
    )
    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "serialNumber": uuid.uuid5(uuid.NAMESPACE_URL, identity).urn,
        "version": 1,
        "metadata": {
            "timestamp": timestamp,
            "tools": tool_metadata,
            "component": {
                "type": "firmware",
                "bom-ref": image_reference,
                "name": f"xila-{board}",
                "version": commit,
                "components": files,
            },
        },
        "components": listed,
        "dependencies": dependencies,
    }


def run(command, environment=None):
    return subprocess.check_output(command, text=True, env=environment)


def package_directories(metadata, packages):
    """The source directory of each package of the build, from `cargo metadata`."""
    directories = {
        (package["name"], package["version"], commit_of(package["source"])):
            Path(package["manifest_path"]).parent
        for package in metadata["packages"]
    }
    return {key: directories[key] for key in packages}


def describe(cargo_cyclonedx, manifest, target, features, environment, members):
    """Run cargo-cyclonedx and return the document of the package of `manifest`.

    cargo-cyclonedx writes one file next to the manifest of every workspace
    member: keep the wanted one and delete all of them.
    """
    written = [member / f"{TEMPORARY_NAME}.json" for member in members]
    try:
        subprocess.run(
            [cargo_cyclonedx, "cyclonedx", "-qq", "--manifest-path", str(manifest),
             "--target", target, *features, "--no-build-deps", "--format", "json",
             "--spec-version", "1.6", "--override-filename", TEMPORARY_NAME],
            check=True, env=environment,
        )
        return json.loads((manifest.parent / f"{TEMPORARY_NAME}.json").read_text())
    finally:
        for path in written:
            path.unlink(missing_ok=True)


def inventory(board, output, root):
    toolchain, target, package, arguments = read_record(root / "target/build-record" / board)
    features = feature_arguments(arguments)
    cargo = run(["rustup", "which", "--toolchain", toolchain, "cargo"]).strip()
    rustc = run(["rustup", "which", "--toolchain", toolchain, "rustc"]).strip()
    # The configuration of the workspace gives compiler flags that only the
    # toolchain of the build accepts. Continuous integration forces colors,
    # which would put escape sequences into the output that this script reads.
    environment = os.environ | {"CARGO": cargo, "RUSTC": rustc, "CARGO_TERM_COLOR": "never"}
    # `--locked` also keeps the lockfile unchanged in the later Cargo calls.
    tree = run([cargo, "tree", "--locked", "--package", package, "--target", target,
                "--edges", "normal,no-proc-macro", "--prefix", "depth",
                "--format", "{p}|{f}", *features], environment)
    root_key, packages, edges = parse_tree(tree)
    metadata = json.loads(run(
        [cargo, "metadata", "--locked", "--format-version", "1",
         "--filter-platform", target, *features], environment,
    ))
    directories = package_directories(metadata, packages)
    workspace = set(metadata["workspace_members"])
    document = describe(
        "cargo-cyclonedx", directories[root_key] / "Cargo.toml", target, features, environment,
        [Path(item["manifest_path"]).parent
         for item in metadata["packages"] if item["id"] in workspace],
    )
    # The package of the board is the subject of the cargo-cyclonedx document.
    subject = {
        "type": "library",
        "name": root_key[0],
        "version": root_key[1],
        "description": document["metadata"]["component"].get("description", ""),
        "purl": document["metadata"]["component"]["purl"],
    }
    components = select_components(packages, [subject, *document["components"]])

    release = root / "target/board-release" / board
    images = {
        path.name: file_digest(path)
        for path in release.iterdir() if path.suffix in (".bin", ".img")
    }
    if f"{board}.bin" not in images:
        raise ValueError(f"{release} holds no firmware image: run the release task first")
    additional = [standard_library(run([rustc, "-vV"]), toolchain)]
    bootloader = release / f"{board}-bootloader.bin"
    if bootloader.is_file():
        additional.append(bootloader_component(bootloader))
    applications = application_components(board, root, os.environ)
    additional += applications

    commit = run(["git", "-C", str(root), "rev-parse", "HEAD"]).strip()
    timestamp = run(["git", "-C", str(root), "show", "-s", "--format=%cI", "HEAD"]).strip()
    native = native_components(packages, directories)
    result = compose(
        board, commit, timestamp, document["metadata"]["tools"], root_key, components, edges,
        native, additional, images,
    )
    system_root = Path(run([rustc, "--print", "sysroot"]).strip())
    texts = license_texts.render(
        board, commit, result["components"],
        component_texts(
            metadata, packages, directories, native, applications, system_root, root,
        ),
    )
    output.mkdir(parents=True, exist_ok=True)
    path = output / f"{board}.cdx.json"
    path.write_text(json.dumps(result, indent=2) + "\n")
    print(f"{path}: {len(result['components'])} components")
    path = output / f"{board}.licenses.txt"
    path.write_text(texts, encoding="utf-8")
    print(f"{path}: {path.stat().st_size} bytes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("board", help="board identifier, for example esp32-generic")
    parser.add_argument(
        "--output", type=Path,
        help="output directory (default: the release directory of the board)",
    )
    arguments = parser.parse_args()
    output = arguments.output or Path("target/board-release") / arguments.board
    try:
        inventory(arguments.board, output, Path.cwd())
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from error


if __name__ == "__main__":
    main()
