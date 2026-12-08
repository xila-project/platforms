"""Report the stack frames and the static call chains of a board firmware.

`stack_report.py BOARD` reads a firmware ELF that was built with stack information:

- Rust frame sizes, from the `.stack_sizes` section that `-Z emit-stack-sizes`
  writes;
- C frame sizes, from the `.su` files that `-fstack-usage` writes;
- direct calls, from the disassembly of the ELF.

It prints the largest frames and the deepest chains of direct calls, writes the
same text to the GitHub job summary and writes a JSON file. It has no budget and
never fails because of a size (decision 0047). `mise run stack-report:BOARD`
builds the ELF and runs this script.

The result is not a safe maximum. See `LIMITS`.
"""

import argparse
import json
import os
from pathlib import Path
import re
import struct
import subprocess

import size_report

ROOT = Path(__file__).resolve().parents[2]
REPORT_VERSION = 1
FRAME_COUNT = 15
CHAIN_COUNT = 10
# The summary names each function of a chain with a frame of this size or more.
# It counts the smaller ones together.
CHAIN_FRAME_BYTES = 128
LIMITS = (
    "These numbers are not a safe maximum stack use. Read a chain as a lower bound of the "
    "worst case. A chain does not follow calls through function pointers or `dyn` traits. "
    "The executor polls each task that way, so a task chain starts at the poll: the frames "
    "of the entry point and of the executor add to it. C code calls back into Rust through "
    "function pointers, such as the LittleFS block device and the LVGL callbacks. A chain "
    "counts a recursion once. It does not add interrupt frames. It ignores a frame that the "
    "build gives no size for, such as a prebuilt compiler routine or assembly code. A chain "
    "is a static path, so the firmware does not necessarily run it."
)


class StackError(Exception):
    """A build output or a tool is not usable."""


def read_leb128(data, position):
    """Return an unsigned LEB128 number and the position after it."""
    value = shift = 0
    while True:
        byte = data[position]
        position += 1
        value |= (byte & 0x7F) << shift
        shift += 7
        if not byte & 0x80:
            return value, position


def parse_stack_sizes(data):
    """Return the frame size of each function address of a 32-bit `.stack_sizes` section."""
    sizes = {}
    position = 0
    while position < len(data):
        (address,) = struct.unpack_from("<I", data, position)
        size, position = read_leb128(data, position + 4)
        # Bit 0 of an Arm address selects the Thumb instruction set.
        address &= ~1
        # The linker gives the entry of a discarded function the address 0.
        if address:
            sizes[address] = max(size, sizes.get(address, 0))
    return sizes


def c_name(name):
    """Return a C function name without the numbers of its compiler clones.

    GCC names a clone `name.constprop` in a `.su` file and `name.constprop.0` in
    the symbol table, which `nm --demangle` prints as `name$constprop$0`.
    """
    return re.sub(r"\.\d+(?=\.|$)", "", name.replace("$", "."))


def parse_stack_usage(texts):
    """Return the frame size of each C function of the `.su` file contents."""
    sizes = {}
    for text in texts:
        for line in text.splitlines():
            fields = line.split("\t")
            if len(fields) < 3:
                continue
            name = c_name(fields[0].rsplit(":", 1)[-1])
            size = int(fields[1])
            # Static functions of different files can share a name. Keep the
            # smallest frame, so that a chain stays a lower bound.
            sizes[name] = min(size, sizes.get(name, size))
    return sizes


def parse_symbols(text):
    """Return `{address: (size, name)}` of the code symbols of `nm -S -n -C` output."""
    functions = {}
    for line in text.splitlines():
        match = re.fullmatch(r"([0-9a-f]+) (?:([0-9a-f]+) )?([tTwW]) (.+)", line)
        if match is None:
            continue
        address = int(match[1], 16)
        name = match[4]
        # Mapping symbols and local labels mark places inside a function.
        if name.startswith(("$", ".L")):
            continue
        size = int(match[2], 16) if match[2] else 0
        if address not in functions or size > functions[address][0]:
            functions[address] = (size, name)
    return functions


INSTRUCTION = re.compile(r"^\s*([0-9a-f]+):\s+(\S+)\s*(.*)$")
ARM_BRANCH = re.compile(r"b(?:eq|ne|cs|cc|hs|lo|mi|pl|vs|vc|hi|ls|ge|lt|gt|le|al)?(?:\.w|\.n)?")
TARGET = re.compile(r"(?:0x)?([0-9a-f]+) <")
# The value of the literal that an Xtensa `l32r` loads, as GNU objdump prints it.
XTENSA_LITERAL = re.compile(r"\(([0-9a-f]+) <")
# Xtensa instructions whose first operand is not a register that they write.
XTENSA_READS = ("s32", "s16i", "s8i", "ss", "wsr", "wur", "b", "j", "loop", "ret")


def parse_calls(text, functions, architecture):
    """Return `{address: (calls, tail_calls, indirect)}` from `objdump -d` output.

    `calls` keep the frame of the caller. `tail_calls` do not. `indirect` tells
    whether the function has a call that the disassembly does not resolve.
    """
    starts = sorted(functions)
    result = {address: (set(), set(), [False]) for address in starts}
    index = -1
    literals = {}
    for line in text.splitlines():
        match = INSTRUCTION.match(line)
        if match is None:
            continue
        address, mnemonic, operands = int(match[1], 16), match[2], match[3]
        moved = False
        while index + 1 < len(starts) and starts[index + 1] <= address:
            index += 1
            moved = True
        if moved:
            literals = {}
        if index < 0:
            continue
        start = starts[index]
        size = functions[start][0]
        if size and address >= start + size:
            continue
        calls, tail_calls, indirect = result[start]
        target = TARGET.match(operands)
        target = int(target[1], 16) if target else None
        if architecture == "arm":
            if mnemonic == "bl" and target in result:
                calls.add(target)
            elif mnemonic == "blx" and operands.startswith("r"):
                indirect[0] = True
            elif mnemonic == "bx" and not operands.startswith("lr"):
                indirect[0] = True
            elif ARM_BRANCH.fullmatch(mnemonic) and target in result and target != start:
                tail_calls.add(target)
        elif architecture == "xtensa":
            # `literals` holds the registers that still have a value from `l32r`.
            register = operands.split(",")[0].strip()
            window = re.fullmatch(r"callx?(0|4|8|12)", mnemonic)
            if window:
                if mnemonic.startswith("callx"):
                    if literals.get(register) in result:
                        calls.add(literals[register])
                    else:
                        indirect[0] = True
                elif target in result:
                    calls.add(target)
                # The callee writes the registers from the window increment up.
                # `call0` has no window and keeps none of them.
                first = int(window[1])
                literals = {name: value for name, value in literals.items() if int(name[1:]) < first}
            elif mnemonic == "j" and target in result and target != start:
                tail_calls.add(target)
            elif not mnemonic.startswith(XTENSA_READS):
                literals.pop(register, None)
                literal = XTENSA_LITERAL.search(operands) if mnemonic == "l32r" else None
                if literal:
                    literals[register] = int(literal[1], 16)
        else:
            raise StackError(f"Unknown architecture: {architecture}")
    return {address: (calls, tails, indirect[0]) for address, (calls, tails, indirect) in result.items()}


def deepest_chains(frames, calls):
    """Return `{address: (bytes, next address or None, recursive)}`.

    A depth-first walk drops each call that closes a recursion, so that every
    chain is a path of the remaining calls.
    """
    chains = {}
    active = set()
    recursive = set()
    for root in calls:
        if root in chains:
            continue
        stack = [root]
        while stack:
            address = stack[-1]
            if address in chains:
                stack.pop()
                continue
            direct, tails, _ = calls[address]
            if address not in active:
                active.add(address)
                for callee in sorted(direct | tails):
                    if callee in active:
                        recursive.add(address)
                    elif callee not in chains:
                        stack.append(callee)
                continue
            frame = frames.get(address, 0)
            best = (frame, None)
            for callees, kept in ((direct, frame), (tails, 0)):
                for callee in sorted(callees):
                    if callee in chains:
                        total = kept + chains[callee][0]
                        if total > best[0]:
                            best = (total, callee)
            is_recursive = address in recursive or (best[1] is not None and chains[best[1]][2])
            chains[address] = (best[0], best[1], is_recursive)
            active.discard(address)
            stack.pop()
    return chains


def chain_of(chains, address):
    path = []
    while address is not None:
        path.append(address)
        address = chains[address][1]
    return path


def analyze(functions, rust_frames, c_frames, calls):
    """Return the report body from the parsed build outputs."""
    frames = {}
    languages = {}
    for address, (_, name) in functions.items():
        if address in rust_frames:
            frames[address], languages[address] = rust_frames[address], "Rust"
        elif c_name(name) in c_frames:
            frames[address], languages[address] = c_frames[c_name(name)], "C"
    if not any(language == "Rust" for language in languages.values()):
        raise StackError("No Rust function has a frame size: build with -Z emit-stack-sizes")
    if "C" not in languages.values():
        raise StackError("No C function has a frame size: build the C code with -fstack-usage")

    largest = sorted(frames, key=lambda address: (-frames[address], functions[address][1]))
    chains = deepest_chains(frames, calls)
    called = set()
    for address, (direct, tails, _) in calls.items():
        called |= (direct | tails) - {address}
    # A chain starts where no direct call arrives: the entry point, the
    # interrupt handlers and every function that only a pointer reaches.
    roots = sorted(
        (address for address in calls if address not in called),
        key=lambda address: (-chains[address][0], functions[address][1]),
    )
    return {
        "functions": len(functions),
        "with_frame": len(frames),
        "indirect_callers": sum(1 for _, _, indirect in calls.values() if indirect),
        "largest_frames": [
            {"name": functions[address][1], "bytes": frames[address], "language": languages[address]}
            for address in largest[:FRAME_COUNT]
        ],
        "deepest_chains": [
            {
                "bytes": chains[root][0],
                "recursive": chains[root][2],
                "frames": [
                    {"name": functions[address][1], "bytes": frames.get(address)}
                    for address in chain_of(chains, root)
                ],
            }
            for root in roots[:CHAIN_COUNT]
        ],
    }


def shorten(name, limit=110):
    """Return a readable form of a demangled name: no nested generic arguments."""
    output = []
    depth = 0
    for index, character in enumerate(name):
        closes = character == ">" and (index == 0 or name[index - 1] != "-")
        if closes:
            depth -= 1
        if depth < 2:
            output.append(character)
        if character == "<":
            depth += 1
            if depth == 2:
                output.append("..")
    short = "".join(output)
    if len(short) > limit:
        short = short[: limit // 2] + ".." + short[-limit // 2 :]
    return short.replace("|", "\\|")


def chain_lines(frames):
    """Return one line for each large frame and one for each run of small frames."""
    lines = []
    count = total = 0
    for frame in [*frames, None]:
        size = (frame["bytes"] or 0) if frame else 0
        if frame is not None and size < CHAIN_FRAME_BYTES:
            count += 1
            total += size
            continue
        if count:
            lines.append(f"{count} smaller ({total})")
            count = total = 0
        if frame is not None:
            lines.append(f"`{shorten(frame['name'])}` ({size})")
    return lines


def markdown(report, base=None):
    def change(current, previous):
        return f"{current - previous:+}" if previous is not None else "-"

    base_frames = {}
    for frame in (base or {}).get("largest_frames", []):
        base_frames.setdefault(frame["name"], frame["bytes"])
    largest = report["largest_frames"][0]["bytes"]
    deepest = report["deepest_chains"][0]["bytes"]
    base_largest = base["largest_frames"][0]["bytes"] if base else None
    base_deepest = base["deepest_chains"][0]["bytes"] if base else None
    lines = [
        f"{LIMITS}",
        "",
        "| Metric | Current (bytes) | Change (bytes) |",
        "| --- | ---: | ---: |",
        f"| Largest frame | {largest} | {change(largest, base_largest)} |",
        f"| Deepest static chain | {deepest} | {change(deepest, base_deepest)} |",
        "",
        f"{report['with_frame']} of {report['functions']} functions have a frame size. "
        f"{report['indirect_callers']} functions have a call that no chain follows.",
        "",
        "Largest frames:",
        "",
        "| Frame (bytes) | Change (bytes) | Language | Function |",
        "| ---: | ---: | --- | --- |",
    ]
    for frame in report["largest_frames"]:
        lines.append(
            f"| {frame['bytes']} | {change(frame['bytes'], base_frames.get(frame['name']))} "
            f"| {frame['language']} | `{shorten(frame['name'])}` |"
        )
    lines += ["", "Deepest static chains, from the first function to the last call:", ""]
    for number, chain in enumerate(report["deepest_chains"], 1):
        note = ", with recursion" if chain["recursive"] else ""
        lines.append(
            f"{number}. **{chain['bytes']} bytes**, {len(chain['frames'])} functions{note}:"
        )
        lines += [f"    - {line}" for line in chain_lines(chain["frames"])]
    return "\n".join(lines)


def run_tool(command):
    result = subprocess.run(command, capture_output=True, text=True, errors="replace")
    if result.returncode != 0:
        raise StackError(f"{command[0]} failed: {result.stderr.strip()}")
    return result.stdout


def measure(identifier, architecture, elf, objdump, nm, usage_directory):
    sections = size_report.elf_sections(elf)
    stack_sizes = b"".join(content for name, content, _ in sections if name == ".stack_sizes")
    functions = parse_symbols(run_tool([nm, "--print-size", "--numeric-sort", "--demangle", elf]))
    calls = parse_calls(
        run_tool([objdump, "-d", "--no-show-raw-insn", elf]), functions, architecture
    )
    c_frames = parse_stack_usage(
        path.read_text(encoding="utf-8", errors="replace")
        for path in sorted(Path(usage_directory).rglob("*.su"))
    )
    return {
        "version": REPORT_VERSION,
        "board": identifier,
        **analyze(functions, parse_stack_sizes(stack_sizes), c_frames, calls),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("board", help="board identifier, such as nano-33-ble")
    parser.add_argument("--architecture", required=True, choices=("arm", "xtensa"))
    parser.add_argument("--elf", required=True)
    parser.add_argument("--objdump", required=True)
    parser.add_argument("--nm", required=True)
    parser.add_argument("--usage-directory", required=True, help="directory that holds the .su files")
    parser.add_argument(
        "--base", default="target/stack-base", help="directory with the base branch JSON report"
    )
    parser.add_argument("--output", default="target/stack-report")
    arguments = parser.parse_args()
    try:
        report = measure(
            arguments.board, arguments.architecture, arguments.elf, arguments.objdump,
            arguments.nm, arguments.usage_directory,
        )
        base = None
        base_path = ROOT / arguments.base / f"{arguments.board}.json"
        if base_path.is_file():
            base = json.loads(base_path.read_text(encoding="utf-8"))
            if base.get("version") != REPORT_VERSION:
                base = None
        output = ROOT / arguments.output
        output.mkdir(parents=True, exist_ok=True)
        (output / f"{arguments.board}.json").write_text(
            json.dumps(report, indent=2) + "\n", encoding="utf-8"
        )
    except (StackError, size_report.BudgetError, OSError, KeyError, ValueError) as error:
        raise SystemExit(f"error: {error}") from error
    text = f"## Stack report: {arguments.board}\n\n{markdown(report, base)}\n"
    (output / f"{arguments.board}.md").write_text(text, encoding="utf-8")
    print(text)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with Path(summary).open("a", encoding="utf-8") as file:
            file.write(text + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
