#!/usr/bin/env python3
"""Check that the code that runs with the flash cache off does not use flash.

    tools/dev/flash_cache_off.py OBJDUMP ELF

esp-hal places the code that runs while flash cannot be read in the section
`.rwtext.checked`. A read of a constant in flash, or a call of a function in
flash, crashes the board there. The linker script of esp-hal rejects such a
reference, but GNU ld, which links the Xtensa boards, does not see a reference
to a local symbol. Most Rust functions and all switch tables and merged
constants are local symbols (decision 0052, platforms#439).

This check reads the disassembly of the section. It takes the value of each
literal that a function loads (`l32r`) and the target of each direct call or
jump, and fails when one of them is in a section in flash. It also fails for
an address in `.rwtext`, because that code can use flash.

It does not see an address that the code computes, a pointer that the code
reads from RAM, or a call through such a pointer. Padding that only a backward
branch follows can also hide an instruction.
"""

import re
import struct
import subprocess
import sys
from pathlib import Path

SECTION = ".rwtext.checked"
# The addresses where each chip maps flash: code, then data. PSRAM shares the
# data range, so a violation is an address in a section of the ELF.
FLASH_WINDOWS = {
    "ESP32": ((0x400C2000, 0x40C00000), (0x3F400000, 0x3F800000)),
    "ESP32-S3": ((0x42000000, 0x44000000), (0x3C000000, 0x3E000000)),
}
SECTION_ALLOCATED = 0x2
SYMBOL_TABLE = 2
NO_BITS = 8
SYMBOL_FUNCTION = 2

INSTRUCTION = re.compile(r"^\s*([0-9a-f]+):\s+(\S+)\s*(.*)$")
ADDRESS = re.compile(r"(?:^|\s)(?:0x)?([0-9a-f]{8})\b")


BRANCH = re.compile(r"^(?:b[a-z0-9]+|j|loop[a-z]*)(?:\.n)?$")


class CheckError(Exception):
    """The ELF cannot be checked."""


class Elf:
    """The sections and the functions of a 32-bit little-endian ELF."""

    def __init__(self, path):
        self.data = Path(path).read_bytes()
        if self.data[:6] != b"\x7fELF\x01\x01":
            raise CheckError(f"{path}: not a 32-bit little-endian ELF file")
        (table,) = struct.unpack_from("<I", self.data, 0x20)
        entry_size, count, names_index = struct.unpack_from("<HHH", self.data, 0x2E)
        headers = [
            struct.unpack_from("<IIIIIIIIII", self.data, table + index * entry_size)
            for index in range(count)
        ]
        names = headers[names_index][4]
        # Name, type, flags, address, offset, size and link of each section.
        self.sections = [
            (self.text(names + header[0]), *header[1:7]) for header in headers
        ]

    def text(self, offset):
        return self.data[offset : self.data.index(b"\0", offset)].decode("utf-8", "replace")

    def range(self, name):
        for section, _kind, _flags, address, _offset, size, _link in self.sections:
            if section == name and size:
                return address, address + size
        return None

    def read_word(self, address):
        for _name, kind, flags, start, offset, size, _link in self.sections:
            if flags & SECTION_ALLOCATED and kind != NO_BITS and start <= address <= start + size - 4:
                return struct.unpack_from("<I", self.data, offset + address - start)[0]
        return None

    def flash_windows(self):
        """Return the flash ranges of the chip, which the address of `.text` identifies."""
        text = self.range(".text")
        for windows in FLASH_WINDOWS.values():
            if text and windows[0][0] <= text[0] < windows[0][1]:
                return windows
        raise CheckError("`.text` is not in the flash of a known chip")

    def forbidden(self):
        """Return the name, start and end of each section that the code must not use."""
        windows = self.flash_windows()
        return [
            (name, address, address + size)
            for name, _kind, flags, address, _offset, size, _link in self.sections
            if flags & SECTION_ALLOCATED
            and size
            and (name == ".rwtext" or any(start <= address < end for start, end in windows))
        ]

    def functions(self, start, end):
        """Return the start, end and name of each function in the address range."""
        functions = set()
        for _name, kind, _flags, _address, offset, size, link in self.sections:
            if kind != SYMBOL_TABLE:
                continue
            names = self.sections[link][4]
            for entry in range(offset, offset + size, 16):
                name, value, length, information = struct.unpack_from("<IIIB", self.data, entry)
                if information & 0xF == SYMBOL_FUNCTION and length and start <= value < end:
                    functions.add((value, value + length, self.text(names + name)))
        return sorted(functions)


def instructions(lines):
    """Return the address and the line of each instruction."""
    return [(int(match[1], 16), line) for line in lines if (match := INSTRUCTION.match(line))]


def aligned(lines, functions, disassemble):
    """Return the instructions of the functions, without the padding between them.

    The assembler can put a padding byte after a return or a jump, to align a
    branch target. objdump decodes this byte as an instruction and shifts the next
    instructions. When a branch goes into the middle of a decoded instruction,
    `disassemble(start, end)` decodes the function again from the branch target.
    """
    decoded = instructions(lines)
    result = []
    for start, end, _name in functions:
        body = [entry for entry in decoded if start <= entry[0] < end]
        while True:
            starts = {address for address, _line in body}
            targets = []
            for address, line in body:
                match = INSTRUCTION.match(line)
                target = ADDRESS.search(match[3]) if BRANCH.match(match[2]) else None
                if target and address < int(target[1], 16) < end:
                    targets.append(int(target[1], 16))
            shifted = min((target for target in targets if target not in starts), default=None)
            if shifted is None:
                break
            before = [entry for entry in body if entry[0] < shifted]
            # The last instruction before the target contains it: this is the padding.
            body = before[:-1] + instructions(disassemble(shifted, end))
        result += [line for _address, line in body]
    return result


def violations(disassembly, functions, read_word, forbidden):
    """Return a message for each use of a forbidden section.

    Literal pools are between the functions and can decode as instructions, so
    only the instructions inside a function count.
    """
    messages = []
    for line in disassembly:
        match = INSTRUCTION.match(line)
        if not match:
            continue
        address = int(match[1], 16)
        function = next((name for start, end, name in functions if start <= address < end), None)
        if function is None:
            continue
        mnemonic = match[2].split(".")[0]
        if mnemonic not in ("l32r", "call0", "call4", "call8", "call12", "j"):
            continue
        operand = ADDRESS.search(match[3])
        if operand is None:
            raise CheckError(f"0x{address:08x}: no address in `{line.strip()}`")
        value = int(operand[1], 16)
        targets = [("uses", value)]
        if mnemonic == "l32r":
            literal = read_word(value)
            if literal is None:
                raise CheckError(f"0x{address:08x}: no literal at 0x{value:08x}")
            targets = [("reads its literal from", value), ("loads the address", literal)]
        for verb, target in targets:
            for section, start, end in forbidden:
                # The linker can put a literal in `.rwtext`, which is RAM.
                if verb.startswith("reads") and section == ".rwtext":
                    continue
                if start <= target < end:
                    messages.append(f"0x{address:08x} {function}: {verb} 0x{target:08x} in {section}")
    return messages


def main():
    if len(sys.argv) != 3:
        sys.exit(f"Usage: {sys.argv[0]} OBJDUMP ELF")
    objdump, path = sys.argv[1:]
    elf = Elf(path)
    section = elf.range(SECTION)
    if section is None:
        raise CheckError(f"{path}: no section {SECTION}")
    functions = elf.functions(*section)
    if not functions:
        raise CheckError(f"{path}: no function symbols in {SECTION}")

    def disassemble(start, end):
        return subprocess.run(
            [
                objdump,
                "-d",
                "--no-show-raw-insn",
                "-j",
                SECTION,
                f"--start-address=0x{start:x}",
                f"--stop-address=0x{end:x}",
                path,
            ],
            check=True,
            capture_output=True,
            text=True,
        ).stdout.splitlines()

    disassembly = aligned(disassemble(*section), functions, disassemble)
    messages = violations(disassembly, functions, elf.read_word, elf.forbidden())
    if messages:
        print("Code that runs with the flash cache off uses flash:", file=sys.stderr)
        print("\n".join(messages), file=sys.stderr)
        sys.exit(1)
    size = section[1] - section[0]
    print(f"Flash cache: checked {len(functions)} functions in {SECTION} ({size} bytes)")


if __name__ == "__main__":
    try:
        main()
    except (CheckError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
