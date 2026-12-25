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

The check also reads all other code, to prove that the section holds each
function that runs with a cache off. Other code must not call the cache guard of
esp-hal or a ROM function that reads or changes the flash. It can suspend a cache
through the ROM, as esp-hal does at the start of the ESP32-S3. The code from this
call to the call that resumes the cache must then obey the same rule as the
section, and must not jump out of this range.

Limits:
- The check does not find an address that the code reads from RAM, such as a
  function pointer or a table of pointers.
- Outside the section, it does not find an address that a register got before the
  call that suspends the cache.
- It does not find code that turns the cache of the ESP32 off through a register.
"""

import argparse
from bisect import bisect_right
from collections import namedtuple
from pathlib import Path
import re
import sys

from stack_frames import (
    FUNCTION, INSTRUCTION, LITERAL, StackError, load_allow_list, output,
)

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
DISASSEMBLY = "Disassembly of section "
TARGET = re.compile(r"^([0-9a-f]{8}) <")
DIRECT_JUMP = re.compile(r"^(call\d+|j)$")
CALL = re.compile(r"^callx?\d+$")
# The last operand of a jump, a branch or a loop.
DESTINATION = re.compile(r"(?:^|, )([0-9a-f]{8}) <[^>]*>$")
# ROM functions that suspend and resume a cache. The names that end with
# `_Autoload` change only the prefetch, and the cache stays on.
SUSPEND = re.compile(r"^(rom_)?Cache_((Suspend|Disable)_[ID]Cache|Read_Disable(_rom)?)$")
RESUME = re.compile(r"^(rom_)?Cache_((Resume|Enable)_[ID]Cache|Read_Enable(_rom)?)$")
# The code that calls one of these functions runs with the cache off, during the
# call or after it.
CACHE_GUARD = re.compile(r"\bcache::(suspend_caches|CacheGuard>?::suspend\w*)$")
FLASH_OPERATION = re.compile(r"^(esp_rom_(spi|opi)flash_(erase|read|write)\w*|SPI(Erase|Read|Write)\w*)$")

Symbol = namedtuple("Symbol", "address size section name function")
Reference = namedtuple("Reference", "function address action value symbol")


class Firmware:
    """The sections, the symbols and the checked code of one `objdump` text."""

    def __init__(self, lines):
        self.sections = {}
        self.instructions = []
        # The functions outside the checked section that call a function above.
        self.callers = []
        self.suspending = {}
        self.resuming = set()
        symbols = {}
        section, function = CHECKED, []
        for line in lines:
            if match := SYMBOL.match(line):
                address, flags, area, size, name = match.groups()
                # `d` marks the symbol of a section or a file, which names nothing.
                if "d" not in flags:
                    symbol = Symbol(int(address, 16), int(size, 16), area, name, "F" in flags)
                    if (SUSPEND.match(name) or CACHE_GUARD.search(name)
                            or area == "*ABS*" and FLASH_OPERATION.match(name)):
                        self.suspending[symbol.address] = name
                    elif RESUME.match(name):
                        self.resuming.add(symbol.address)
                    # An alias with a size or a function flag gives more information.
                    known = symbols.get(symbol.address)
                    if not known or (symbol.function, symbol.size) > (known.function, known.size):
                        symbols[symbol.address] = symbol
            elif match := SECTION.match(line):
                start = int(match[3], 16)
                self.sections[match[1]] = range(start, start + int(match[2], 16))
            elif match := INSTRUCTION.match(line):
                instruction = (
                    int(ADDRESS.match(line)[1], 16), match[1], (match[2] or "").strip())
                (self.instructions if section == CHECKED else function).append(instruction)
            elif FUNCTION.match(line):
                self.add_caller(function)
                function = []
            elif line.startswith(DISASSEMBLY):
                section = line.removeprefix(DISASSEMBLY).removesuffix(":")
        self.add_caller(function)
        self.symbols = [symbols[address] for address in sorted(symbols)]
        self.functions = [
            symbol for symbol in self.symbols if symbol.function and symbol.section == CHECKED]

    def add_caller(self, function):
        """Keep `function` if it refers to a function that needs the cache off."""
        if any(referred(*instruction[1:]) in self.suspending for instruction in function):
            self.callers.append(function)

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


def referred(mnemonic, operands):
    """Return the address that an instruction loads, calls or jumps to, if the text shows it."""
    if mnemonic == "l32r":
        match = LITERAL.match(operands)
        return int(match["value"], 16) if match else None
    match = TARGET.match(operands) if DIRECT_JUMP.match(mnemonic) else None
    return int(match[1], 16) if match else None


def preceding(symbols, address):
    """Return the last of the sorted `symbols` that does not start after `address`."""
    index = bisect_right([symbol.address for symbol in symbols], address)
    return symbols[index - 1] if index else None


def permitted(firmware, chip, address):
    """Return whether code that runs with the cache off can use `address`."""
    section = firmware.section(address)
    other_code = section != CHECKED and (section or "").startswith(".rwtext")
    return not other_code and not any(address in area for area in FLASH[chip])


def find_references(firmware, chip):
    """Return each reference from the checked section that the rule does not permit."""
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
            if permitted(firmware, chip, value):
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


def find_unchecked_code(firmware, chip):
    """Return each wrong use of the cache or of the flash outside the checked section."""
    found = []
    for function in firmware.callers:
        for index, (address, mnemonic, operands) in enumerate(function):
            value = referred(mnemonic, operands)
            if value not in firmware.suspending:
                continue
            name = firmware.describe(address)
            symbol = firmware.suspending[value]
            end = resume_index(firmware, function, index) if SUSPEND.match(symbol) else None
            if end is None:
                action = "suspends and does not resume" if SUSPEND.match(symbol) else "uses"
                found.append(Reference(name, address, action, value, symbol))
                continue
            window = function[index:end + 1]
            found += [
                Reference(f"{name}, with a cache off,", *reference)
                for reference in window_references(firmware, chip, window)
            ]
    return found


def resume_index(firmware, function, start):
    """Return the index of the call that resumes the cache after `start`, if any."""
    loaded = False
    for index in range(start, len(function)):
        _address, mnemonic, operands = function[index]
        loaded = loaded or referred(mnemonic, operands) in firmware.resuming
        if loaded and CALL.match(mnemonic):
            return index
    return None


def window_references(firmware, chip, window):
    """Return each reference of code outside the section that a suspended cache does not permit."""
    addresses = range(window[0][0], window[-1][0] + 1)
    for address, mnemonic, operands in window:
        value = referred(mnemonic, operands)
        if mnemonic == "l32r" and value is None:
            yield address, "loads", None, "a literal that the text does not show"
        elif mnemonic == "l32r" or CALL.match(mnemonic):
            if value is not None and not permitted(firmware, chip, value):
                action = "loads" if mnemonic == "l32r" else "calls"
                yield address, action, value, firmware.describe(value)
        elif match := DESTINATION.search(operands):
            if int(match[1], 16) not in addresses:
                yield address, "jumps to", int(match[1], 16), "code after the cache resumes or before"
        elif mnemonic == "jx" or mnemonic.startswith("ret"):
            yield address, "leaves the code before the cache resumes with", None, mnemonic


def check(firmware, chip, allowed):
    """Return `(report_lines, failed)`.

    An allow list entry matches a reference when the function name and the
    symbol name contain its texts.
    """
    if not firmware.functions:
        raise StackError(f"the firmware has no function in {CHECKED}")
    lines = [
        f"Flash cache: checked {len(firmware.functions)} functions of {CHECKED} "
        f"and {len(firmware.callers)} other function(s) that use the cache or the flash"]
    used = []
    failed = 0
    for reference in find_references(firmware, chip) + find_unchecked_code(firmware, chip):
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
            f"Error: {failed} wrong reference(s). This code runs while a flash cache is off, and a "
            "read of flash then stops the board. Move the constant to RAM, and the function to "
            f"{CHECKED}. If the code cannot use the address while the cache "
            f"is off, add it to tools/ci/{ALLOW_LIST.name} with an issue and a reason.")
    return lines, bool(failed)


def read_firmware(objdump, elf):
    """Return the `Firmware` of an ELF."""
    return Firmware((
        output(objdump, "-h", "-t", "--demangle", str(elf))
        + output(objdump, "-d", "--no-show-raw-insn", str(elf))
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
