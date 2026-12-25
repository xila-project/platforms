"""Fail when a function of a WT32 board firmware has a large stack frame.

`stack_frames.py --gcc-version VERSION BOARD` reads the linked firmware ELF that
the board build wrote. It disassembles the ELF with the Espressif binutils and
reads the stack frame of each function from its prologue. The limit of a board
is a quarter of its main stack, which the linker symbols `_stack_start` and
`_stack_end` give. `stack_frames.toml` lists the known large frames.

The check covers every function of the firmware, not only the boot path. The
boot code and then the executor, which polls every task, run on the main stack.
They reach many functions through function pointers, which a disassembly does
not resolve.
"""

import argparse
from pathlib import Path
import re
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[2]
ALLOW_LIST = Path(__file__).with_name("stack_frames.toml")
BOARDS = {
    "wt32-sc01": ("WT32-SC01", "esp32"),
    "wt32-sc01-plus": ("WT32-SC01 Plus", "esp32s3"),
}
# A frame may use at most this fraction of the main stack.
LIMIT_DIVISOR = 4
# The number of frames that a passing check prints, to show the headroom.
LARGEST_SHOWN = 5
ALLOW_KEYS = ("boards", "function", "maximum_bytes", "issue", "reason")

FUNCTION = re.compile(r"^([0-9a-f]+) <(.+)>:$")
INSTRUCTION = re.compile(r"^\s*[0-9a-f]+:\s+(\S+)(?:\s+(.*))?$")
# The value of the literal that `l32r` loads, as in
# `a8, 400d0020 <_stext> (ffff5f00 <...>)`.
LITERAL = re.compile(r"^(?P<register>a\d+), (?P<address>[0-9a-f]+) <[^>]*> \((?P<value>[0-9a-f]+)[ )]")
# Calls, jumps, branches, returns and loops end the prologue.
END_OF_PROLOGUE = re.compile(r"(call|j|b|ret|loop)")


class StackError(Exception):
    """The allow list or the firmware is not usable."""


def signed(value):
    """Return a 32-bit immediate, as `objdump` prints it, as a signed integer."""
    number = int(value, 0)
    return number - (1 << 32) if number >= 1 << 31 else number


def step(registers, mnemonic, operands):
    """Update `registers` with the effect of one prologue instruction.

    A register holds `(uses_stack_pointer, offset)`. A register that this
    function cannot follow is removed.
    """
    mnemonic = mnemonic.removesuffix(".n")
    if mnemonic == "l32r":
        match = LITERAL.match(operands)
        if match:
            registers[match["register"]] = (False, signed("0x" + match["value"]))
        else:
            registers.pop(operands.split(",")[0], None)
        return
    arguments = [argument.strip() for argument in operands.split(",")]
    target = arguments[0]
    value = None
    if mnemonic == "movi":
        value = (False, signed(arguments[1]))
    elif mnemonic == "mov" or (mnemonic == "or" and arguments[1] == arguments[2]):
        value = registers.get(arguments[1])
    elif mnemonic in ("addi", "addmi"):
        source = registers.get(arguments[1])
        if source:
            value = (source[0], source[1] + signed(arguments[2]))
    elif mnemonic in ("add", "sub"):
        left, right = registers.get(arguments[1]), registers.get(arguments[2])
        # A stack pointer may be on one side only: on either side of `add`,
        # on the left of `sub`.
        if left and right and not right[0]:
            value = (left[0], left[1] + (right[1] if mnemonic == "add" else -right[1]))
        elif left and right and not left[0] and mnemonic == "add":
            value = (True, left[1] + right[1])
    elif mnemonic == "slli":
        source = registers.get(arguments[1])
        if source and not source[0]:
            value = (False, signed(str((source[1] << int(arguments[2], 0)) & 0xFFFFFFFF)))
    elif mnemonic.startswith(("s8", "s16", "s32")):
        return  # A store writes memory, not its first operand.
    if value is None:
        registers.pop(target, None)
    else:
        registers[target] = value


def parse_frames(lines):
    """Return `(frames, dynamic, skipped)`.

    `lines` is the output of `objdump -d --no-show-raw-insn`. `frames` holds
    `(bytes, address, symbol)` for each function with a stack frame. A windowed
    Xtensa function starts with `entry a1, N`. `entry` can allocate at most
    32,760 bytes. For a larger frame, the compiler allocates a small one,
    computes the new stack pointer in a register and sets it with
    `movsp a1, aX`.

    A variable length array also uses `movsp`, with a size that is known only
    at run time. It can come before the first branch or call. `dynamic` holds
    the frames where this script cannot follow the value. They keep the size
    of `entry`.

    `skipped` is the number of symbols that do not start with `entry`: call0
    functions, interrupt vectors and other assembly code.
    """
    frames = []
    dynamic = []
    symbols = 0
    function = None  # The function whose prologue is being read.

    def close():
        nonlocal function
        if function and function["bytes"] is not None:
            frames.append((function["bytes"], function["address"], function["symbol"]))
        function = None

    for line in lines:
        header = FUNCTION.match(line)
        if header:
            close()
            symbols += 1
            function = {
                "address": int(header[1], 16), "symbol": header[2], "bytes": None,
                "registers": {"a1": (True, 0)},
            }
            continue
        if function is None:
            continue
        instruction = INSTRUCTION.match(line)
        if not instruction:
            continue
        mnemonic, operands = instruction[1], (instruction[2] or "").strip()
        if function["bytes"] is None:
            # Only a function that starts with `entry` has a windowed frame.
            if mnemonic == "entry" and operands.startswith("a1,"):
                function["bytes"] = int(operands.split(",")[1], 0)
            else:
                function = None
        elif mnemonic == "movsp" and operands.startswith("a1,"):
            value = function["registers"].get(operands.split(",")[1].strip())
            if value and value[0] and value[1] <= 0:
                function["bytes"] -= value[1]
            else:
                dynamic.append((function["bytes"], function["address"], function["symbol"]))
            close()
        elif END_OF_PROLOGUE.match(mnemonic):
            close()
        else:
            step(function["registers"], mnemonic, operands)
    close()
    return frames, dynamic, symbols - len(frames)


def main_stack_size(symbol_table):
    """Return the bytes of the main stack from the output of `nm`."""
    addresses = {}
    for line in symbol_table.splitlines():
        fields = line.split()
        if len(fields) == 3 and fields[2] in ("_stack_start", "_stack_end"):
            addresses[fields[2]] = int(fields[0], 16)
    if len(addresses) != 2 or addresses["_stack_start"] <= addresses["_stack_end"]:
        raise StackError("The firmware has no `_stack_start` and `_stack_end` symbols")
    return addresses["_stack_start"] - addresses["_stack_end"]


def load_allow_list(path, target, targets=BOARDS, kind="board", keys=ALLOW_KEYS):
    """Return the allow list entries of `target`, one of `targets`.

    `kind` names a target. Its plural is the field that lists the targets of an
    entry. Each entry must have a value for each of `keys`.
    """
    field = f"{kind}s"
    entries = tomllib.loads(path.read_text(encoding="utf-8")).get("allow", [])
    for entry in entries:
        missing = [key for key in keys if not entry.get(key)]
        if missing:
            raise StackError(f"{path.name}: an entry has no {', '.join(missing)}: {entry}")
        unknown = [name for name in entry[field] if name not in targets]
        if unknown:
            raise StackError(f"{path.name}: unknown {kind} {', '.join(unknown)}")
    return [entry for entry in entries if target in entry[field]]


def check(frames, dynamic, names, stack, allowed):
    """Return `(report_lines, failed)`.

    `frames` is sorted by decreasing size. `names` maps a symbol to its
    demangled name. An allow list entry matches a function when the demangled
    name contains its `function` text. The functions of `dynamic` are listed
    and do not fail the check.
    """
    limit = stack // LIMIT_DIVISOR
    lines = [
        f"Main stack: {stack:,} bytes. Frame limit: {limit:,} bytes, a quarter of it.",
        "",
        f"{'bytes':>9}  {'result':<12}  function",
    ]
    used = []
    failed = 0
    for index, (size, address, symbol) in enumerate(frames):
        if size <= limit and index >= LARGEST_SHOWN:
            break
        name = names.get(symbol, symbol)
        result = "ok"
        note = ""
        if size > limit:
            entry = next((entry for entry in allowed if entry["function"] in name), None)
            if entry is None:
                result = "TOO LARGE"
            else:
                used.append(entry)
                if size > entry["maximum_bytes"]:
                    result = "GREW"
                    note = f" (allowed up to {entry['maximum_bytes']:,} bytes: {entry['issue']})"
                else:
                    result = "allowed"
                    note = f" ({entry['issue']})"
            failed += result != "allowed"
        lines.append(f"{size:>9,}  {result:<12}  {name} at {address:#010x}{note}")
    for entry in allowed:
        if entry not in used:
            lines.append(
                f"Note: no frame above the limit matches `{entry['function']}`. "
                "Remove this entry from the allow list."
            )
    for size, address, symbol in dynamic:
        lines.append(
            f"Dynamic frame, not checked: {names.get(symbol, symbol)} at {address:#010x} "
            f"({size:,} bytes before the run-time allocation)."
        )
    if failed:
        lines += [
            "",
            f"Error: {failed} stack frame(s) exceed the limit. Such a frame can overflow "
            "the main stack and stop the board at boot. Make the frame smaller (build the "
            "large value in its heap allocation, or keep the function that holds it out "
            "of line). If the frame must stay, add it to tools/ci/stack_frames.toml with "
            "an issue and a reason.",
        ]
    return lines, bool(failed)


def toolchain_binaries(gcc_version, chip):
    """Return the directory and prefix of the Espressif binutils."""
    compiler = subprocess.run(
        ["rustup", "which", "--toolchain", "esp", "rustc"],
        check=True, capture_output=True, text=True,
    ).stdout.strip()
    directory = Path(compiler).parents[1] / "xtensa-esp-elf" / f"esp-{gcc_version}" \
        / "xtensa-esp-elf" / "bin"
    return f"{directory}/xtensa-{chip}-elf-"


def output(*command, **options):
    return subprocess.run(command, check=True, capture_output=True, text=True, **options).stdout


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--gcc-version", required=True, help="version of the Espressif GCC")
    parser.add_argument("board", choices=BOARDS)
    parser.add_argument("--elf", type=Path, help="default: target/espressif-emulator/BOARD.elf")
    options = parser.parse_args(arguments)
    name, chip = BOARDS[options.board]
    elf = options.elf or ROOT / "target" / "espressif-emulator" / f"{options.board}.elf"
    try:
        if not elf.is_file():
            raise StackError(f"{elf}: build the firmware first")
        prefix = toolchain_binaries(options.gcc_version, chip)
        stack = main_stack_size(output(prefix + "nm", str(elf)))
        allowed = load_allow_list(ALLOW_LIST, options.board)
        frames, dynamic, skipped = parse_frames(
            output(prefix + "objdump", "-d", "--no-show-raw-insn", str(elf)).splitlines()
        )
        if not frames:
            raise StackError(f"{elf}: no function starts with `entry`")
        frames.sort(key=lambda frame: (-frame[0], frame[1]))
        # Demangle only the names that the report can print.
        count = max(LARGEST_SHOWN, sum(frame[0] > stack // LIMIT_DIVISOR for frame in frames))
        symbols = [frame[2] for frame in frames[:count] + dynamic]
        demangled = output(prefix + "c++filt", "--no-verbose", input="\n".join(symbols)).splitlines()
        lines, failed = check(frames, dynamic, dict(zip(symbols, demangled)), stack, allowed)
    except StackError as error:
        print(f"Error: {error}", file=sys.stderr)
        return 1
    print(
        f"{name} stack frames ({len(frames):,} functions read, "
        f"{skipped:,} symbols without `entry` skipped)"
    )
    print("\n".join(lines))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
