"""Fail when code that runs with the flash cache off refers to flash.

`flash_cache_references.py --objdump OBJDUMP --chip CHIP ELF` reads the section
`.rwtext.checked` of a linked Xtensa firmware. esp-hal keeps the code there that
runs while the flash cache is off. A read of flash then stops the board with a
cache error.

The linker script of esp-hal has the same rule, but GNU ld applies it to global
symbols only. Most Rust functions and constants are local, so a wrong reference
links without an error. The RISC-V boards link with LLD, which finds each direct
reference, so they do not need this check.

The section must refer to neither flash nor the RAM code outside the section,
because that code can read flash. On Xtensa, code gets an address from a literal
that `l32r` loads, or from the target of a direct call or jump. The check reads
both. `flash_cache_references.toml` lists the references that are safe.

Limits: the check does not find an address that the code reads from RAM, such as
a function pointer or a table of pointers.
"""

import argparse
from bisect import bisect_right
from collections import namedtuple
from pathlib import Path
import re
import sys

from stack_frames import INSTRUCTION, LITERAL, StackError, load_allow_list, output

ALLOW_LIST = Path(__file__).with_name("flash_cache_references.toml")
ALLOW_KEYS = ("chips", "function", "symbol", "issue", "reason")
CHECKED = ".rwtext.checked"
# The addresses where each chip maps the flash: constants, then code.
FLASH = {
    "esp32": (range(0x3F400000, 0x3F800000), range(0x400D0000, 0x40400000)),
    "esp32s3": (range(0x3C000000, 0x3E000000), range(0x42000000, 0x44000000)),
}

# `  0 .rwtext.checked 00000fd8  40378400 ...` of `objdump -h`.
SECTION = re.compile(r"^\s*\d+ (\S+)\s+([0-9a-f]{8})  ([0-9a-f]{8})  ")
# `40378464 g     F .rwtext.checked	00000110 name` of `objdump -t`.
SYMBOL = re.compile(r"^([0-9a-f]{8}) (.{7}) (\S+)\t([0-9a-f]{8}) (?:\.hidden )?(.+)$")
ADDRESS = re.compile(r"^\s*([0-9a-f]+):")
TARGET = re.compile(r"^([0-9a-f]{8}) <")
DIRECT_JUMP = re.compile(r"^(call\d+|j)$")

Symbol = namedtuple("Symbol", "address size section name function")
Reference = namedtuple("Reference", "function address action value symbol")


class Firmware:
    """The sections, the symbols and the checked code of one `objdump` text."""

    def __init__(self, lines):
        self.sections = {}
        self.instructions = []
        symbols = {}
        for line in lines:
            if match := SYMBOL.match(line):
                address, flags, section, size, name = match.groups()
                # `d` marks the symbol of a section or a file, which names nothing.
                if "d" not in flags:
                    symbol = Symbol(int(address, 16), int(size, 16), section, name, "F" in flags)
                    # An alias with a size or a function flag gives more information.
                    known = symbols.get(symbol.address)
                    if not known or (symbol.function, symbol.size) > (known.function, known.size):
                        symbols[symbol.address] = symbol
            elif match := SECTION.match(line):
                start = int(match[3], 16)
                self.sections[match[1]] = range(start, start + int(match[2], 16))
            elif match := INSTRUCTION.match(line):
                self.instructions.append(
                    (int(ADDRESS.match(line)[1], 16), match[1], (match[2] or "").strip()))
        self.symbols = [symbols[address] for address in sorted(symbols)]
        self.functions = [
            symbol for symbol in self.symbols if symbol.function and symbol.section == CHECKED]

    def section(self, address):
        """Return the name of the section that holds `address`, if any."""
        return next((name for name, area in self.sections.items() if address in area), None)

    def describe(self, address):
        """Return the symbol and the section of `address`."""
        section = self.section(address)
        if section is None:
            return "no section"
        nearest = preceding([item for item in self.symbols if item.section == section], address)
        offset = address - nearest.address if nearest else 0
        # The compiler gives most Rust constants and switch tables no symbol.
        if nearest is None or 0 < nearest.size <= offset:
            return f"data without a symbol in {section}"
        return f"{nearest.name}{f'+{offset:#x}' if offset else ''} in {section}"


def preceding(symbols, address):
    """Return the last of the sorted `symbols` that does not start after `address`."""
    index = bisect_right([symbol.address for symbol in symbols], address)
    return symbols[index - 1] if index else None


def find_references(firmware, chip):
    """Return each reference from the checked section that the rule does not permit."""
    def permitted(address):
        section = firmware.section(address)
        other_code = section != CHECKED and (section or "").startswith(".rwtext")
        return not other_code and not any(address in area for area in FLASH[chip])

    def in_function(address):
        function = preceding(firmware.functions, address)
        return function is not None and address < function.address + function.size

    # The disassembler also decodes the literal pools between the functions. Skip
    # the words that the code of a function loads, but read all other bytes, so
    # that a function without a symbol is not lost.
    literals = {
        int(match["address"], 16) // 4
        for address, mnemonic, operands in firmware.instructions
        if mnemonic == "l32r" and in_function(address) and (match := LITERAL.match(operands))
    }
    found = {}
    for address, mnemonic, operands in firmware.instructions:
        jump = DIRECT_JUMP.match(mnemonic)
        if mnemonic != "l32r" and not jump:
            continue
        if not in_function(address) and {address // 4, (address + 2) // 4} & literals:
            continue
        match = TARGET.match(operands) if jump else LITERAL.match(operands)
        if match:
            value = int(match[1] if jump else match["value"], 16)
            if permitted(value):
                continue
            symbol = firmware.describe(value)
        elif jump or not in_function(address):
            continue
        else:
            # A literal outside the section: the text does not show its value.
            value, symbol = None, "a literal outside the section"
        function = preceding(firmware.functions, address)
        name = function.name if function else CHECKED
        if function and not in_function(address):
            name = f"code after {name}"
        reference = Reference(name, address, "calls" if jump else "loads", value, symbol)
        found.setdefault((name, value), reference)
    return list(found.values())


def check(firmware, chip, allowed):
    """Return `(report_lines, failed)`.

    An allow list entry matches a reference when the function name and the
    symbol name contain its texts.
    """
    if not firmware.functions:
        raise StackError(f"the firmware has no function in {CHECKED}")
    lines = [f"Flash cache: checked {len(firmware.functions)} functions of {CHECKED}"]
    used = []
    failed = 0
    for reference in find_references(firmware, chip):
        entry = next(
            (entry for entry in allowed
             if entry["function"] in reference.function and entry["symbol"] in reference.symbol),
            None)
        value = "" if reference.value is None else f"{reference.value:#010x}, "
        text = (f"{reference.function} at {reference.address:#010x} "
                f"{reference.action} {value}{reference.symbol}")
        if entry:
            used.append(entry)
            lines.append(f"  allowed: {text} ({entry['issue']})")
        else:
            failed += 1
            lines.append(f"  ERROR: {text}")
    for entry in allowed:
        if entry not in used:
            lines.append(
                f"Note: no reference matches `{entry['function']}` and `{entry['symbol']}`. "
                "Remove this entry from the allow list if no build needs it.")
    if failed:
        lines.append(
            f"Error: {failed} reference(s) to flash or to unchecked RAM code. This code runs "
            "while the flash cache is off, and a read of flash then stops the board. Move the "
            "constant or the function to RAM. If the code cannot use the address while the cache "
            f"is off, add it to tools/ci/{ALLOW_LIST.name} with an issue and a reason.")
    return lines, bool(failed)


def read_firmware(objdump, elf):
    """Return the `Firmware` of an ELF."""
    return Firmware((
        output(objdump, "-h", "-t", "--demangle", str(elf))
        + output(objdump, "-d", "--no-show-raw-insn", "-j", CHECKED, str(elf))
    ).splitlines())


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--objdump", required=True, help="the objdump of the Espressif binutils")
    parser.add_argument("--chip", required=True, choices=FLASH)
    parser.add_argument("elf", type=Path)
    options = parser.parse_args(arguments)
    try:
        allowed = load_allow_list(ALLOW_LIST, options.chip, FLASH, "chip", ALLOW_KEYS)
        lines, failed = check(read_firmware(options.objdump, options.elf), options.chip, allowed)
    except StackError as error:
        print(f"Error: {error}", file=sys.stderr)
        return 1
    print("\n".join(lines))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
