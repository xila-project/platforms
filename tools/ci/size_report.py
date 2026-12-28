"""Report the flash and static RAM use of a board firmware image.

`report BOARD` reads the firmware ELF and the application image that the board
build produced. It compares them with the partition and RAM capacity of the
board and with the budgets in `size_budgets.toml`. It prints one table, writes
the same table to the GitHub job summary and writes a JSON file for other
tools. The file also has the largest symbols and the generic functions with
more than one copy. It exits with status 1 when a budget is exceeded or when it
cannot measure the firmware.

`fetch-base BOARD DIRECTORY` downloads the JSON file of the newest commit of the
base branch that has one, so that `report` can print the change. The merge queue
makes most of these files before the commit is on the branch. It never fails the
job.
"""

import argparse
from collections import defaultdict
import csv
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[2]
BUDGETS = Path(__file__).with_name("size_budgets.toml")
REPORT_VERSION = 1
# The ELF section classes. A section belongs to the first prefix that matches.
# `.rwtext` is the code that the ESP32 runs from its separate instruction RAM.
SECTION_PREFIXES = (
    (".text", "text"),
    (".rwtext", "text"),
    (".rodata", "rodata"),
    (".data", "data"),
    (".bss", "bss"),
)
RISCV_SECTION_PREFIXES = (
    (".text", "text"),
    (".trap", "ram_code"),
    (".rwtext", "ram_code"),
    (".rodata", "rodata"),
    (".data", "data"),
    (".bss", "bss"),
)
# The instruction RAM and the data RAM of the ESP32-S3 are the same memory. The
# linker script reserves `.rwdata_dummy` in the data RAM with the size of
# `.vectors` and `.rwtext*`, so this code takes RAM from the data and the stack.
SHARED_RAM_SECTION_PREFIXES = (
    (".vectors", "ram_code"),
    (".text", "text"),
    (".rwtext", "ram_code"),
    (".rodata", "rodata"),
    (".data", "data"),
    (".bss", "bss"),
)
XTENSA = 94
RISCV = 243
SECTIONS = ("text", "rodata", "data", "bss", "ram_code")
SYMBOL_TABLE = 2
ALLOCATED = 2
FUNCTION = 2
# The limits keep the JSON file below 100 KB.
LARGEST_SYMBOLS = 200
NAME_CHARACTERS = 300
SUMMARY_BYTES = 95_000
UNITS = {"KiB": 1024, "MiB": 1024 * 1024, "GiB": 1024 * 1024 * 1024}
REQUIRED_KEYS = (
    "name", "elf", "partition", "ram_bytes", "ram_source",
    "flash_budget_bytes", "flash_reason",
    "static_ram_budget_bytes", "static_ram_reason",
)


class BudgetError(Exception):
    """The budget file or a board build output is not usable."""


def parse_size(value):
    """Return a size in bytes from an integer or from text such as `448 KiB`."""
    if isinstance(value, int):
        return value
    match = re.fullmatch(r"(0[xX][0-9a-fA-F]+|[0-9]+)\s*(KiB|MiB|GiB)?", str(value).strip())
    if match is None:
        raise BudgetError(f"Invalid size: {value!r}")
    return int(match[1], 0) * UNITS.get(match[2], 1)


def read_elf(path):
    """Return the bytes, the machine and the sections of a little-endian ELF.

    A section is its name, type, flags, address, offset, size and link.
    """
    data = Path(path).read_bytes()
    if data[:4] != b"\x7fELF" or len(data) < 64 or data[5] != 1:
        raise BudgetError(f"{path}: not a little-endian ELF file")
    if data[4] == 1:
        (table,) = struct.unpack_from("<I", data, 0x20)
        entry_size, count, names_index = struct.unpack_from("<HHH", data, 0x2E)
        section_format = "<IIIIIIIIII"
    elif data[4] == 2:
        (table,) = struct.unpack_from("<Q", data, 0x28)
        entry_size, count, names_index = struct.unpack_from("<HHH", data, 0x3A)
        section_format = "<IIQQQQIIQQ"
    else:
        raise BudgetError(f"{path}: unknown ELF class")
    (machine,) = struct.unpack_from("<H", data, 0x12)
    sections = [
        struct.unpack_from(section_format, data, table + index * entry_size)[:7]
        for index in range(count)
    ]
    names_offset = sections[names_index][4]
    return data, machine, [(text(data, names_offset + name), *rest) for name, *rest in sections]


def text(data, start):
    """Return the text at `start` that ends with a zero byte."""
    return data[start:data.index(b"\0", start)].decode("utf-8", "replace")


def elf_section_sizes(path, *, extra_sections=()):
    """Return the section sizes of a little-endian ELF."""
    _data, machine, sections = read_elf(path)
    named_sizes = [(name, size) for name, _kind, _flags, _address, _offset, size, _link in sections]
    prefixes = SECTION_PREFIXES
    if machine == RISCV:
        prefixes = RISCV_SECTION_PREFIXES
    elif machine == XTENSA and dict(named_sizes).get(".rwdata_dummy", 0) > 0:
        prefixes = SHARED_RAM_SECTION_PREFIXES
    sizes = dict.fromkeys(SECTIONS, 0)
    for name, size in named_sizes:
        for prefix, section_class in prefixes:
            if name.startswith(prefix):
                sizes[section_class] += size
                break
    if sizes["text"] == 0:
        raise BudgetError(f"{path}: no executable code sections")
    if extra_sections:
        by_name = dict(named_sizes)
        sizes.update((name, by_name.get(name, 0)) for name in extra_sections)
    return sizes


def elf_symbols(path):
    """Return the mangled name, section, size and type of each symbol in memory.

    Symbols with the same address are one symbol: the compiler can give more
    than one name to the same function.
    """
    data, _machine, sections = read_elf(path)
    is_64_bit = data[4] == 2
    entry_format = "<IBBHQQ" if is_64_bit else "<IIIBBH"
    symbols = {}
    for _name, kind, _flags, _address, offset, size, link in sections:
        if kind != SYMBOL_TABLE:
            continue
        entries = data[offset:offset + size]
        for entry in struct.iter_unpack(entry_format, entries):
            if is_64_bit:
                name, info, _other, section, address, length = entry
            else:
                name, address, length, info, _other, section = entry
            # An index after the last section is a special value, such as an absolute symbol.
            if length == 0 or section >= len(sections) or not sections[section][2] & ALLOCATED:
                continue
            symbol = (text(data, sections[link][4] + name), sections[section][0], length, info & 15)
            known = symbols.get((section, address))
            if known is None or (known[2], symbol[0]) < (length, known[0]):
                symbols[section, address] = symbol
    return list(symbols.values())


def demangle(names):
    """Return the readable names without the crate hashes."""
    output = subprocess.run(
        ["c++filt"], input="\n".join(names), capture_output=True, text=True, check=True,
    ).stdout.splitlines()
    return [re.sub(r"(?<=\w)\[[0-9a-f]+\]", "", name) for name in output]


def without_generic_arguments(name):
    """Return the name of a Rust function without its generic arguments.

    `<Vec<u8>>::push::<A>` gives `<Vec>::push`. A `<` starts generic arguments
    after a name or `::`. In another place it starts a type, as in `<Vec>`.
    """
    result, opened = [], []
    for index, character in enumerate(name):
        before = name[index - 1] if index else ""
        if character == "<":
            opened.append(before.isalnum() or before in tuple("_:}"))
            if opened[-1]:
                continue
        elif character == ">" and before != "-" and opened and opened.pop():
            continue
        if not any(opened):
            result.append(character)
    base = "".join(result).replace("::::", "::").removesuffix("::")
    # The element type is the generic argument of the functions of a slice.
    return re.sub(r"<\[[^\[\]]*\]>::", "<[_]>::", base)


def symbol_summary(symbols):
    """Return the largest symbols and the generic functions with more than one copy."""
    names = demangle([name for name, *_ in symbols])
    rows = sorted(
        ((-size, name, section) for name, (_, section, size, _) in zip(names, symbols, strict=True))
    )
    copies = defaultdict(list)
    for name, (mangled, _section, size, kind) in zip(names, symbols, strict=True):
        if kind == FUNCTION and mangled.startswith("_R"):
            copies[without_generic_arguments(name)].append((name, size))
    functions = sorted(
        (-sum(size for _, size in group), base, len(group))
        for base, group in copies.items()
        if len(group) > 1 and any(name != base for name, _ in group)
    )
    summary = {
        "largest_symbols": [
            {"name": shorten(name), "section": section, "size": -size}
            for size, name, section in rows[:LARGEST_SYMBOLS]
        ],
        "repeated_generic_function_count": len(functions),
        "repeated_generic_functions": [],
    }
    used = len(json.dumps(summary))
    for size, base, count in functions:
        entry = {"name": shorten(base), "copies": count, "bytes": -size}
        used += len(json.dumps(entry)) + 2
        if used > SUMMARY_BYTES:
            break
        summary["repeated_generic_functions"].append(entry)
    return summary


def shorten(name):
    return name if len(name) <= NAME_CHARACTERS else name[:NAME_CHARACTERS] + "..."


def partition_capacity(board):
    """Return the bytes of the firmware partition from the layout or the partition table."""
    wanted = board["partition"]
    if "layout" in board:
        layout = tomllib.loads((ROOT / board["layout"]).read_text(encoding="utf-8"))
        for partition in layout["partition"]:
            if partition["name"] == wanted:
                return parse_size(partition["size"])
    elif "partition_table" in board:
        lines = (ROOT / board["partition_table"]).read_text(encoding="utf-8").splitlines()
        rows = csv.reader(line.split("#")[0] for line in lines if line.split("#")[0].strip())
        for row in rows:
            if row[0].strip() == wanted:
                return parse_size(row[4])
    else:
        raise BudgetError(f"{board['name']}: set `layout` or `partition_table`")
    raise BudgetError(f"{board['name']}: no partition named {wanted}")


def image_size(board):
    """Return the bytes of the application image of the board build."""
    if "image" in board:
        path = ROOT / board["image"]
        if not path.is_file() or path.stat().st_size == 0:
            raise BudgetError(f"{path}: the board build did not write the application image")
        return path.stat().st_size
    if "image_log" in board:
        # `espflash save-image` prints `App/part. size: 599,216/3,145,728 bytes`.
        path = ROOT / board["image_log"]
        if not path.is_file():
            raise BudgetError(f"{path}: the board build did not write the image log")
        match = re.search(r"^App/part\. size: *([0-9,]+)/", path.read_text(encoding="utf-8"), re.M)
        if match is None:
            raise BudgetError(f"{path}: no application size line from espflash")
        return int(match[1].replace(",", ""))
    raise BudgetError(f"{board['name']}: set `image` or `image_log`")


def load_budgets(path=BUDGETS):
    """Return the validated budgets of every board, keyed by board identifier."""
    document = tomllib.loads(Path(path).read_text(encoding="utf-8"))
    boards = document["board"]
    for identifier, board in boards.items():
        missing = [key for key in REQUIRED_KEYS if key not in board]
        if missing:
            raise BudgetError(f"{identifier}: missing {', '.join(missing)}")
        for key in ("ram_source", "flash_reason", "static_ram_reason"):
            if not str(board[key]).strip():
                raise BudgetError(f"{identifier}: {key} is empty")
        for key in ("ram_bytes", "flash_budget_bytes", "static_ram_budget_bytes"):
            if type(board[key]) is not int or board[key] <= 0:
                raise BudgetError(f"{identifier}: {key} must be a positive integer")
        if board["static_ram_budget_bytes"] > board["ram_bytes"]:
            raise BudgetError(f"{identifier}: the static RAM budget is larger than the board RAM")
        if board["flash_budget_bytes"] > partition_capacity(board):
            raise BudgetError(f"{identifier}: the flash budget is larger than its partition")
    return boards


def firmware_elf(board, cargo_target):
    return ROOT / board["elf"].replace("{cargo_target}", cargo_target)


def measure(identifier, board, cargo_target):
    elf = firmware_elf(board, cargo_target)
    if not elf.is_file():
        raise BudgetError(f"{elf}: the board build did not write the firmware ELF")
    sections = elf_section_sizes(elf)
    # Zero is a section that the report does not know, not a small firmware.
    if sections["data"] + sections["bss"] == 0:
        raise BudgetError(f"{elf}: no `.data` and `.bss` bytes, so the static RAM is wrong")
    if board.get("code_in_data_ram") and sections["ram_code"] == 0:
        raise BudgetError(f"{elf}: no code in the data RAM, so the static RAM is wrong")
    return {
        "version": REPORT_VERSION,
        "board": identifier,
        "image": image_size(board),
        **sections,
        "static_ram": sections["data"] + sections["bss"] + sections["ram_code"],
        "partition": partition_capacity(board),
        "ram": board["ram_bytes"],
        "image_budget": board["flash_budget_bytes"],
        "static_ram_budget": board["static_ram_budget_bytes"],
    }


# Each row: label, report key, budget key, capacity key.
ROWS = (
    ("Image", "image", "image_budget", "partition"),
    (".text", "text", None, None),
    (".rodata", "rodata", None, None),
    (".data", "data", None, None),
    (".bss", "bss", None, None),
    ("RAM code", "ram_code", None, None),
    ("Static RAM", "static_ram", "static_ram_budget", "ram"),
)
HEADER = (
    "| Board | Metric | Current (bytes) | Base (bytes) | Change (bytes) "
    "| Budget (bytes) | Capacity (bytes) | Capacity used (%) |"
)
SEPARATOR = "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |"


def exceeded(report):
    """Return the names of the budgets that the report exceeds."""
    names = []
    if report["image"] > report["image_budget"]:
        names.append("Image")
    if report["static_ram"] > report["static_ram_budget"]:
        names.append("Static RAM")
    return names


def table(report, base=None):
    rows = [HEADER, SEPARATOR]
    for label, key, budget_key, capacity_key in ROWS:
        current = report[key]
        previous = base.get(key) if base else None
        change = f"{current - previous:+}" if previous is not None else "-"
        budget = report[budget_key] if budget_key else "-"
        capacity = report[capacity_key] if capacity_key else "-"
        used = f"{100 * current / capacity:.1f}" if capacity_key else "-"
        previous_text = previous if previous is not None else "-"
        rows.append(
            f"| {report['board']} | {label} | {current} | {previous_text} | {change} "
            f"| {budget} | {capacity} | {used} |"
        )
    return "\n".join(rows)


def run_report(arguments):
    boards = load_budgets(arguments.budgets)
    if arguments.board not in boards:
        raise BudgetError(f"{arguments.board}: no entry in {arguments.budgets}")
    cargo_target = os.environ.get("CARGO_TARGET_DIR", "target")
    report = measure(arguments.board, boards[arguments.board], cargo_target)
    # The budgets do not need the symbols, so a missing tool does not fail the report.
    if shutil.which("c++filt"):
        report.update(symbol_summary(elf_symbols(firmware_elf(boards[arguments.board], cargo_target))))
    else:
        print("No `c++filt` on PATH: the JSON file has no symbols.", file=sys.stderr)
    base = None
    base_path = Path(arguments.base) / f"{arguments.board}.json" if arguments.base else None
    if base_path is not None and base_path.is_file():
        base = json.loads(base_path.read_text(encoding="utf-8"))
        if base.get("version") != REPORT_VERSION:
            base = None
    output = ROOT / arguments.output
    output.mkdir(parents=True, exist_ok=True)
    (output / f"{arguments.board}.json").write_text(json.dumps(report) + "\n", encoding="utf-8")
    rows = table(report, base)
    print(rows)
    failures = exceeded(report)
    note = "" if base else "No base branch report is available, so the change is not shown.\n\n"
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with Path(summary).open("a", encoding="utf-8") as file:
            file.write(f"## Size report: {boards[arguments.board]['name']}\n\n{note}{rows}\n\n")
            if failures:
                file.write(f"**Budget exceeded: {', '.join(failures)}.**\n\n")
    if failures:
        print(
            f"Budget exceeded: {', '.join(failures)}. Reduce the size, or change the budget "
            f"and its reason in {Path(arguments.budgets).name} in the same pull request.",
            file=sys.stderr,
        )
        return 1
    return 0


def run_fetch_base(arguments):
    """Download the report of the newest commit on the base branch. Never fail."""
    repository = os.environ.get("GITHUB_REPOSITORY")
    branch = os.environ.get("GITHUB_BASE_REF") or "main"
    if not repository:
        print("GITHUB_REPOSITORY is not set: no base branch report.")
        return 0
    directory = Path(arguments.directory)
    name = f"size-report-{arguments.board}"

    def lines(path, query):
        return subprocess.run(
            ["gh", "api", f"repos/{repository}/{path}", "--jq", query],
            capture_output=True, text=True,
        ).stdout.splitlines()

    # The run of the merge queue has the branch of the queue, so find the report
    # by the commit. A run of a pull request has a commit that is not on the branch.
    artifacts = lines(
        f"actions/artifacts?name={name}&per_page=100",
        '.artifacts[] | select(.expired | not) | "\\(.workflow_run.head_sha) \\(.workflow_run.id)"',
    )
    runs = dict(line.split() for line in reversed(artifacts))
    for commit in lines(f"commits?sha={branch}&per_page=50", ".[].sha"):
        if commit not in runs:
            continue
        subprocess.run(
            ["gh", "run", "download", runs[commit], "--repo", repository,
             "--name", name, "--dir", str(directory)],
            capture_output=True, text=True,
        )
        if (directory / f"{arguments.board}.json").is_file():
            print(f"Base branch report: commit {commit} on {branch}, run {runs[commit]}.")
            return 0
    print(f"No size report found for the last commits on {branch}.")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    report = commands.add_parser("report", help="print the size table and check the budgets")
    report.add_argument("board")
    report.add_argument("--budgets", default=BUDGETS)
    report.add_argument("--base", help="directory with the base branch JSON report")
    report.add_argument("--output", default="target/size-report")
    fetch = commands.add_parser("fetch-base", help="download the base branch report")
    fetch.add_argument("board")
    fetch.add_argument("directory")
    arguments = parser.parse_args()
    try:
        if arguments.command == "report":
            return run_report(arguments)
        return run_fetch_base(arguments)
    except (BudgetError, OSError, KeyError, ValueError) as error:
        raise SystemExit(f"error: {error}") from error


if __name__ == "__main__":
    raise SystemExit(main())
