"""The license and notice texts of the components of a released board image.

tools/ci/inventory.py calls this module with the components of the inventory
and with the source directory of each one. The texts come from these sources.
Where a source holds none, they come from the unchanged copies in `licenses`
(COPIES). The module writes equal texts one time and names the components that
use each of them (documentation/decisions/0082).
"""

import hashlib
import html
import io
import json
from pathlib import Path, PurePosixPath
import re
import tarfile
import urllib.request

# The names of license and notice files, for example LICENSE-MIT, LICENCES.md,
# COPYRIGHT, UNLICENSE and LICENSE_TLSF.txt.
FILE_NAME = re.compile(r"(un)?licen[cs]e|copying|copyright|notice", re.IGNORECASE)
# Directories whose code no image holds.
SKIPPED_DIRECTORIES = {
    ".git", "examples", "language-bindings", "node_modules", "samples", "target",
    "test-tools", "tests",
}
SOURCE_SUFFIXES = {".c", ".h", ".py", ".rs", ".sh"}

# The components that may have no license text, by the reason. A reviewer adds
# a name only after a check that the source of the component holds no license
# or notice file. The output lists these components with their reason.
EXCEPTIONS = {
    "The package and its repository, at the commit of the release, hold no license or notice file.": """
        dispatch hexf-parse portable_atomic_enum sdio ultraviolet
    """.split(),
    "The application bundle holds no license file of its own.": """
        dev.xila.calculator dev.xila.clock dev.xila.digits dev.xila.hardware-lab
        dev.xila.pixel-painter dev.xila.serpent dev.xila.story-writer dev.xila.synth
        dev.xila.text-editor dev.xila.tile-merge dev.xila.weather
    """.split(),
    "The bootloader is a binary file. The release has no ESP-IDF source to read.": [
        "esp-idf-bootloader",
    ],
}

# The license texts that a component needs and its sources do not hold as a
# license file. Each file in `licenses` is an unchanged copy of a file, or of
# the lines that the address gives. The entry gives the address of the original
# at its commit, and the components that the copy goes with. Where a component
# offers a choice of licenses, one copy is enough. Check an entry when an
# update changes the license of its component.
#
# The `.a` libraries of esp-wifi-sys 0.4.0 are the same files, byte for byte, as
# in esp-wireless-drivers-3rdparty at c68389d7 (ESP-IDF v6.1-255-g4dbfecac7e3).
# That gives the addresses of their texts. Compare the files again when the
# version changes.
# The madsmtm/objc2 releases 0.6 and 0.3 have no text: their copy is a later file.
COPIES_DIRECTORY = Path(__file__).parent / "licenses"
COPIES = {
    "cortex-m-MIT.txt": (
        "https://github.com/rust-embedded/cortex-m/blob/b79801ce4884fe46105b562f701a7d2fd5c586c7/LICENSE-MIT",
        "cortex-m cortex-m-rt"
    ),
    "embassy-MIT.txt": (
        "https://github.com/embassy-rs/embassy/blob/50c6aac5b9b3b0af18f5a7d61725cc8e4d1f7acb/LICENSE-MIT",
        "embassy-embedded-hal embassy-executor embassy-executor-timer-queue "
        "embassy-futures embassy-hal-internal embassy-net-driver "
        "embassy-net-driver-channel embassy-nrf embassy-sync embassy-time "
        "embassy-time-driver embassy-time-queue-utils embassy-usb embassy-usb-driver "
        "embassy-usb-synopsys-otg"
    ),
    "embedded-graphics-MIT.txt": (
        "https://github.com/embedded-graphics/embedded-graphics/blob/3b7458ff9e0e5201191366f442297ba49d1ff2c5/LICENSE-MIT",
        "embedded-graphics-core"
    ),
    "embedded-storage-MIT.txt": (
        "https://github.com/rust-embedded-community/embedded-storage/blob/e1dc3560e8890e6e70d726572fad5d8effb8e8ab/LICENSE-MIT",
        "embedded-storage"
    ),
    "esp-hal-MIT.txt": (
        "https://github.com/esp-rs/esp-hal/blob/7d67ff719af9d2b1cc31131898a4b76b110c7107/LICENSE-MIT",
        "esp-bootloader-esp-idf esp-config esp-hal esp-metadata-generated esp-phy "
        "esp-println esp-radio esp-radio-rtos-driver esp-riscv-rt esp-rom-sys "
        "esp-rtos esp-sync xtensa-lx xtensa-lx-rt"
    ),
    "esp-wifi-sys-MIT.txt": (
        "https://github.com/esp-rs/esp-wifi-sys/blob/5bd8857ccc0e385629aaff0e60d447a594ecfa0c/LICENSE-MIT",
        "esp-wifi-sys-esp32c3 esp-wifi-sys-esp32s3"
    ),
    "esp-pacs-MIT.txt": (
        "https://github.com/esp-rs/esp-pacs/blob/98ed50c73b229aa665bf332cd44fea0cd6736415/LICENSE-MIT",
        "esp32 esp32c3 esp32c6 esp32s3"
    ),
    "lvgl_rust-MIT.txt": (
        "https://github.com/AlixANNERAUD/lvgl_rust/blob/edd0d1ad77c533527667863c40d0abf283fe7a2f/LICENSE",
        "lvgl-rust lvgl-rust-sys"
    ),
    "scoped-mutex-MIT.txt": (
        "https://github.com/tosc-rs/scoped-mutex/blob/545a521cc1763cfd7783f9eb7f50760bb9f8ce69/LICENSE-MIT",
        "mutex-traits"
    ),
    "nanoglia-Apache-2.0.txt": (
        "https://github.com/AlixANNERAUD/nanoglia/blob/9c0e2697bceaa98e1a4609d7b379e66d53cae9d7/LICENSE",
        "nanoglia nanoglia-core nanoglia-tflite"
    ),
    "ufmt-MIT.txt": (
        "https://github.com/japaric/ufmt/blob/f59b61d7ed3dd9d98846f9557f15b556c2959170/LICENSE-MIT",
        "ufmt-write"
    ),
    "rust-void-MIT.txt": (
        "https://github.com/reem/rust-void/blob/a6e061227f47ba8798b7e828ed0ac4e25382eb15/LICENSE-MIT",
        "void"
    ),
    "wasmi-MIT.txt": (
        "https://github.com/wasmi-labs/wasmi/blob/73043945031ca07ab283bcad9d0d45c0c01cb4c7/LICENSE-MIT",
        "wasmi wasmi_collections wasmi_core wasmi_ir"
    ),
    "wasm-tools-MIT.txt": (
        "https://github.com/bytecodealliance/wasm-tools/blob/e66235859a6ec0502bf6f9dcc358953eda4cafcc/LICENSE-MIT",
        "wasmparser"
    ),
    "xarxa-0BSD.txt": (
        "https://github.com/embassy-rs/xarxa/blob/76da8852727532c4e6e8d36421e1e6b2692f824c/LICENSE-0BSD.txt",
        "xarxa-driver"
    ),
    "esp-wireless-drivers-Apache-2.0.txt": (
        "https://github.com/esp-rs/esp-wireless-drivers-3rdparty/blob/c68389d709aa3c617c177905e13971c1600f41fc/LICENSE",
        "esp-wifi-sys-esp32c3 esp-wifi-sys-esp32s3"
    ),
    "printf-MIT.txt": (
        "https://github.com/mpaland/printf/blob/d3b984684bb8a8bdc48cc7a1abecb93ce59bbe3e/LICENSE",
        "esp-wifi-sys-esp32c3 esp-wifi-sys-esp32s3"
    ),
    "wpa_supplicant-COPYING.txt": (
        "https://github.com/espressif/esp-idf/blob/4dbfecac7e3b196d3f6826b3db2fdd5a23708e0d/components/wpa_supplicant/COPYING",
        "esp-wifi-sys-esp32c3 esp-wifi-sys-esp32s3"
    ),
    "wpa_supplicant-README.txt": (
        "https://github.com/espressif/esp-idf/blob/4dbfecac7e3b196d3f6826b3db2fdd5a23708e0d/components/wpa_supplicant/README",
        "esp-wifi-sys-esp32c3 esp-wifi-sys-esp32s3"
    ),
    "esp-idf-Apache-2.0.txt": (
        "https://github.com/espressif/esp-idf/blob/c8fc5f643b7a7b0d3b182d3df610844e3dc9bd74/LICENSE",
        "esp-rom-sys spirv"  # Also the LICENSE of gfx-rs/rspirv at 8afc3d0a, byte for byte.
    ),
    "riscv-ISC.txt": (
        "https://github.com/rust-embedded/riscv/blob/527f6e23946c090490f41dd9dda25c596ec58522/riscv/README.md",
        "riscv"
    ),
    "riscv-rt-ISC.txt": (
        "https://github.com/rust-embedded/riscv/blob/527f6e23946c090490f41dd9dda25c596ec58522/riscv-rt/README.md",
        "riscv-rt"
    ),
    "riscv-pac-ISC.txt": (
        "https://github.com/rust-embedded/riscv/blob/f73533a7d5663fc7ea85d715d828ca9983683761/riscv-pac/README.md",
        "riscv-pac"
    ),
    "nrf-pac-BSD-3-Clause.txt": (
        "https://github.com/embassy-rs/nrf-pac/blob/3cf1e6ffa16d4f1950217c32f1dad30cc8c3e3bb/svd/nrf52840.svd?plain=1#L10-L40",
        "nrf-pac"
    ),
    "montserrat-OFL-1.1.txt": (
        "https://github.com/lvgl/lvgl/blob/a57f5f6880774798fed780267f0c7f7ed28e4973/scripts/generators/built_in_font/font_license/Montserrat/OFL.txt",
        "lvgl"
    ),
    "fontawesome-LICENSE.txt": (
        "https://github.com/lvgl/lvgl/blob/a57f5f6880774798fed780267f0c7f7ed28e4973/scripts/generators/built_in_font/font_license/FontAwesome5/LICENSE.txt",
        "lvgl"
    ),
    "clipboard-win-BSL-1.0.txt": (
        "https://github.com/DoumanAsh/clipboard-win/blob/3b27cf2bfd1adcfa6e0264eb51c1025ddaf0f342/LICENSE",
        "clipboard-win"
    ),
    "dasp_sample-MIT.txt": (
        "https://github.com/rustaudio/sample/blob/97c3bb9b2363c0b46ac1633858bf1054fd02a980/LICENSE-MIT",
        "dasp_sample"
    ),
    "gpu-descriptor-MIT.txt": (
        "https://github.com/zakarumych/gpu-descriptor/blob/bb28b4e55b742e0ea3e7a0968e7ee6287ba0e06a/license/MIT",
        "gpu-descriptor gpu-descriptor-types"
    ),
    "objc2-Sheldon-MIT.txt": (
        "https://github.com/madsmtm/objc2/blob/4fc083f1c6d6784577e38b0ee8dbd344481e2fd2/LICENSE.txt",
        "block2 objc-sys objc2 objc2-app-kit objc2-foundation"
    ),
    "objc2-MIT.txt": (
        "https://github.com/madsmtm/objc2/blob/ee9a7ada2131f5944b8750428e265c15632f2a19/LICENSE-MIT.txt",
        "block2 dispatch2 objc2 objc2-app-kit objc2-audio-toolbox objc2-core-audio "
        "objc2-core-audio-types objc2-core-foundation objc2-core-graphics objc2-encode "
        "objc2-foundation objc2-metal objc2-quartz-core"
    ),
    "profiling-MIT.txt": (
        "https://github.com/aclysma/profiling/blob/8271551172eb6fa4cba47369aedd93790c623df9/LICENSE-MIT",
        "profiling"
    ),
}

# The crates with compiled libraries, and the version whose libraries were
# compared with the sources of their copies. Another version stops the release.
CHECKED_VERSIONS = {
    "esp-rom-sys": "0.1.6",
    "esp-wifi-sys-esp32c3": "0.4.0",
    "esp-wifi-sys-esp32s3": "0.4.0",
}


def copied_texts(name):
    """The (address, text) pairs of the copies for the component `name`."""
    return [
        (f"copy of {address}", read(COPIES_DIRECTORY / file))
        for file, (address, names) in COPIES.items() if name in names.split()
    ]


def is_license_file(path):
    return bool(FILE_NAME.match(path.name)) and path.suffix not in SOURCE_SUFFIXES \
        and path.is_file()


def own_files(directory, stop):
    """The license files of the nearest directory that has some.

    The search starts in `directory` and goes up to `stop`, which is the root
    of the repository that holds a package without its own file.
    """
    for current in (directory, *directory.parents):
        files = sorted(filter(is_license_file, current.iterdir()))
        if files or current == stop or stop not in current.parents:
            return files
    return []


def nested_files(directory, excluded):
    """The license files of the subdirectories: third-party code in a source."""
    files = []
    for path in sorted(directory.iterdir()):
        if path.is_dir() and not path.is_symlink() \
                and path.name not in SKIPPED_DIRECTORIES and path not in excluded:
            files += filter(is_license_file, sorted(path.iterdir()))
            files += nested_files(path, excluded)
    return sorted(set(files))


def read(path):
    return path.read_text(encoding="utf-8", errors="replace")


def relative_name(path, directory):
    """The name of a file for a reader: no path of the build machine."""
    if path.is_relative_to(directory):
        return path.relative_to(directory).as_posix()
    return f"{path.name} of the repository"


def source_texts(directory, stop, license_file=None, excluded=()):
    """The (file name, text) pairs of a source, and if the source has its own.

    A file in a subdirectory covers only a part of the source. It does not
    count as the license text of the component.
    """
    files = own_files(directory, stop)
    if license_file and (directory / license_file).is_file():
        declared = (directory / license_file).resolve()
        if declared not in [path.resolve() for path in files]:
            files.append(declared)
    complete = bool(files)
    files += [path for path in nested_files(directory, set(excluded)) if path not in files]
    return [(relative_name(path, directory), read(path)) for path in files], complete


def download(url):
    if not url.startswith("https://"):
        raise ValueError(f"refusing non-HTTPS bundle URL: {url}")
    with urllib.request.urlopen(url, timeout=60) as response:
        return response.read()


def bundle_texts(component, fetch=download):
    """The license files of the released bundle that an application pins.

    Also return the license expression of the bundle manifest.
    """
    url = component["externalReferences"][0]["url"]
    data = fetch(url)
    if hashlib.sha256(data).hexdigest() != component["hashes"][0]["content"]:
        raise ValueError(f"{url}: the SHA-256 digest is not the pinned one")
    texts, complete, expression = [], False, None
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        for member in sorted(archive.getmembers(), key=lambda item: item.name):
            path = PurePosixPath(member.name)
            if member.name == ".xila/manifest.json":
                manifest = json.load(archive.extractfile(member))
                expression = manifest["metadata"].get("license")
            if not member.isfile() or not FILE_NAME.match(path.name) \
                    or path.suffix in SOURCE_SUFFIXES:
                continue
            complete = complete or len(path.parts) == 1
            content = archive.extractfile(member).read()
            texts.append((member.name, content.decode("utf-8", errors="replace")))
    return texts, complete, expression


def plain_text(fragment):
    """The text of an HTML fragment of the notices of the Rust toolchain."""
    fragment = re.sub(r"<[^>]*>", "", fragment)
    lines = [line.strip() for line in html.unescape(fragment).splitlines()]
    return re.sub(r"\n{3,}", "\n\n", "\n".join(lines)).strip()


def standard_library_texts(system_root):
    """The texts of the Rust standard library of a toolchain.

    The toolchain gives its notices in COPYRIGHT-library.html: the files of the
    Rust repository with the identifiers of their licenses, then the crates of
    the library with their license files. The `licenses` directory holds the
    texts of the identifiers.
    """
    documentation = system_root / "share/doc/rust"
    notices = documentation / "COPYRIGHT-library.html"
    if not notices.is_file():
        return [], False
    in_tree, marker, crates = read(notices).partition('id="out-of-tree-dependencies"')
    if not marker:
        raise ValueError(f"{notices}: unknown format of the notices")
    in_tree = in_tree[:in_tree.rindex("<h2")]
    texts = [(notices.name, plain_text(in_tree))]
    identifiers = set()
    for expression in re.findall(r"<b>License:</b>(.*?)</p>", in_tree, re.DOTALL):
        identifiers.update(re.findall(r"[\w.+-]+", plain_text(expression)))
    for identifier in sorted(identifiers - {"AND", "OR", "WITH"}):
        path = documentation / "licenses" / f"{identifier}.txt"
        if not path.is_file():
            raise ValueError(f"{path} is missing: {notices.name} names {identifier}")
        texts.append((f"licenses/{path.name}", read(path)))
    for section in crates.split("<h3>")[1:]:
        crate = plain_text(section.partition("</h3>")[0]).removeprefix("📦").strip()
        for name, text in re.findall(
            r"<summary><code>(.*?)</code></summary>\s*<pre>(.*?)</pre>", section, re.DOTALL,
        ):
            texts.append((f"{crate}/{plain_text(name)}", html.unescape(text)))
    return texts, True


def normalize(text):
    """The form of a text that decides if two texts are equal."""
    text = text.removeprefix("\ufeff").replace("\r\n", "\n").replace("\r", "\n")
    return "\n".join(line.rstrip() for line in text.split("\n")).strip("\n")


def license_expression(component):
    expressions = []
    for entry in component.get("licenses", []):
        license_entry = entry.get("license", {})
        expression = entry.get("expression") or license_entry.get("id") \
            or license_entry.get("name")
        if expression:
            expressions.append(expression)
    return " AND ".join(expressions) or "not declared"


def render(board, commit, components, sources, exceptions=None, inventory=True):
    """The license file of a board.

    `components` are the components of the inventory. `sources` gives by
    `bom-ref` the result of source_texts() or bundle_texts(); a component that
    is not in it has no source on the build machine. Fail when a component has no license text
    and `exceptions` does not name it. `inventory` tells that a component
    inventory goes with the file.
    """
    exceptions = EXCEPTIONS if exceptions is None else exceptions
    reasons = {name: reason for reason, names in exceptions.items() for name in names}
    listed, missing, unknown, users = [], [], [], {}
    for component in sorted(components, key=lambda item: (item["name"], item["bom-ref"])):
        label = f"{component['name']} {component['version']}"
        checked = CHECKED_VERSIONS.get(component["name"], component["version"])
        if component["version"] != checked:
            raise ValueError(
                f"{label}: the copies of its license texts are checked for {checked}. "
                "Check the libraries and the copies, then change CHECKED_VERSIONS in "
                "tools/ci/license_texts.py"
            )
        texts, complete, *declared = sources.get(component["bom-ref"], ([], False))
        copies = copied_texts(component["name"])
        texts, complete = texts + copies, complete or bool(copies)
        expression = declared[0] if declared and declared[0] else license_expression(component)
        line = f"{label}: {expression}"
        listed.append(line)
        if not complete:
            reason = reasons.get(component["name"])
            if reason is None:
                unknown.append(label)
            missing.append(f"{line}\n    {reason}")
        for name, text in texts:
            users.setdefault(normalize(text), set()).add(f"{label} ({name})")
    if unknown:
        raise ValueError(
            "no license text for: " + ", ".join(unknown) + ". Check the source of each "
            "component, then add it with the reason to EXCEPTIONS in "
            "tools/ci/license_texts.py"
        )
    rule = "=" * 72
    lines = [
        f"Third-party license and notice texts of the {board} images of Xila",
        f"Commit: {commit}",
        "",
        *([f"This file goes with {board}.cdx.json and names the same components."]
          if inventory else []),
        "Each text is a copy of a file in the source of a component, or of a file",
        "of its upstream project. The name of the latter gives its address.",
        "The license expression of a component is the one that its source declares.",
        "",
        rule,
        f"Components ({len(listed)})",
        rule,
        *listed,
        "",
        rule,
        f"Components without a license text of their own ({len(missing)})",
        rule,
        *(missing or ["None."]),
    ]
    ordered = sorted(users.items(), key=lambda item: (sorted(item[1]), item[0]))
    for number, (text, names) in enumerate(ordered, 1):
        lines += [
            "", rule, f"Text {number} of {len(ordered)}, used by:",
            *(f"    {name}" for name in sorted(names)), rule, "", text,
        ]
    return "\n".join(lines) + "\n"


def repository_root(directory, source, root):
    """The directory where the search for the files of a package stops."""
    if source is None:
        return root
    if source.startswith("git+"):
        for current in (directory, *directory.parents):
            if current.parent.parent.name == "checkouts":
                return current
        raise ValueError(f"{directory} is not in a Cargo checkout")
    return directory
