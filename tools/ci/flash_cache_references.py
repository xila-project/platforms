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
word, or from the target of a direct call or jump. The check reads the literal
words from the bytes of the section, because the disassembler can lose its place
at a padding byte in C code. For the calls, it decodes a function again from each
branch target that the disassembler did not show as an instruction.

Code outside the section must not refer to a function that suspends a cache or
that uses the flash directly. The check also looks for the address of such a
function in the words of all other sections, because a table of function pointers
can hold it. `flash_cache_references.toml` lists the references
that a person read and found safe, for one version of esp-hal.

Limits. The check does not find:
- an address of flash that the checked code reads from RAM, such as a function
  pointer;
- an address that code calculates;
- a direct call that the disassembler loses after a padding byte, outside the
  checked section, or when only a backward branch goes to the code after the byte;
- a direct call in assembly code without a function symbol;
- a cache that code turns off through a register, as on the ESP32;
- a flash command through `esp_rom_opiflash_exec_cmd`, which esp-hal uses for the
  PSRAM.
"""

import argparse
from bisect import bisect_right
from collections import defaultdict, namedtuple
from pathlib import Path
import re
import subprocess
import sys
import tomllib

from stack_frames import INSTRUCTION, LITERAL, ROOT, StackError, load_allow_list, output

ALLOW_LIST = Path(__file__).with_name("flash_cache_references.toml")
ALLOW_KEYS = ("chips", "function", "symbol", "esp_hal", "issue", "reason")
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
# ` 40080400 2400403f 00000000  $.@?....` of `objdump -s`.
CONTENTS = re.compile(r"^ ([0-9a-f]{8}) ((?:[0-9a-f]{2,8} ){1,4})")
CONTENTS_HEADER = "Contents of section "
DISASSEMBLY = "Disassembly of section "
ADDRESS = re.compile(r"^\s*([0-9a-f]+):")
LITERAL_ADDRESS = re.compile(r"^a\d+, ([0-9a-f]{8}) <")
TARGET = re.compile(r"^([0-9a-f]{8}) <")
RAW_BYTES = re.compile(r"^[0-9a-f]{4,8}$")
DIRECT_JUMP = re.compile(r"^(call\d+|j)$")
# `bnone a7, a8, 40081279 <...>`, also with the suffix `.n`.
BRANCH = re.compile(r"^(b\w+|j|loop\w*)(\.n)?$")
BRANCH_TARGET = re.compile(r"(?:^|, )([0-9a-f]{8}) <")

# The functions of the linker scripts of `esp-rom-sys` that suspend a cache or use
# the flash, and the cache guard of esp-hal. The names that end with `_Autoload`
# change only the prefetch. The excluded names change only the controller or the pins.
RESTRICTED = re.compile(r"""
    ^(rom_)?Cache_((Suspend|Disable)_[ID]Cache|Freeze_[ID]Cache_Enable)$
    |^Cache_(Read_Disable(_rom)?|Mask_All|MMU_Init|Flash_To_SPIRAM_Copy)$
    |^_?esp_rom_(spi_?|opi)flash_(?!(attach|cache_mode_config|config_\w+|exec_cmd|fix_dummylen
        |legacy_driver_init|pin_config|prepare_encrypted_data|select_\w+|set_drvs)$)
    |^((rom_)?esp|spi|dfu|dfu_updater)_flash_
    |^memspi_host_
    |^(FlashDwnLd|VerifyFlash|detect_spi_flash)
    |^_?SPI(_?(block_|chip_|sector_)?(erase|Erase)|_?(page_program|read_data|write_enable)
        |Read|Write|Lock|Unlock|_Common_Command|_WakeUp)
    |\bcache::(suspend_caches|CacheGuard>?::suspend\w*)$
""", re.VERBOSE)

Symbol = namedtuple("Symbol", "address size section name function")
Reference = namedtuple("Reference", "function address action value symbol")


class Firmware:
    """The sections, the symbols, the checked code and its bytes of one `objdump` text."""

    def __init__(self, lines):
        self.sections = {}
        self.words = {}
        self.instructions = {}
        # The direct calls and jumps that `decode_again` replaced.
        self.replaced = {}
        # The restricted functions, and the references to them from other sections.
        self.restricted = {}
        self.outside = []
        pointers, used = {}, []
        symbols = {}
        section = None
        for line in lines:
            if match := INSTRUCTION.match(line):
                address = int(ADDRESS.match(line)[1], 16)
                mnemonic, operands = match[1], (match[2] or "").strip()
                if section == CHECKED:
                    self.instructions[address] = mnemonic, operands
                elif (value := referred(mnemonic, operands)) in self.restricted:
                    used.append((address, value, mnemonic, operands))
            elif match := SYMBOL.match(line):
                address, flags, area, size, name = match.groups()
                # `d` marks the symbol of a section or a file, which names nothing.
                if "d" not in flags:
                    symbol = Symbol(int(address, 16), int(size, 16), area, name, "F" in flags)
                    if RESTRICTED.search(name):
                        self.restricted[symbol.address] = name
                    # An alias with a size or a function flag gives more information.
                    known = symbols.get(symbol.address)
                    if not known or (symbol.function, symbol.size) > (known.function, known.size):
                        symbols[symbol.address] = symbol
            elif match := SECTION.match(line):
                start = int(match[3], 16)
                self.sections[match[1]] = range(start, start + int(match[2], 16))
            elif match := CONTENTS.match(line):
                start, data = int(match[1], 16), bytes.fromhex(match[2])
                for offset in range(0, len(data) - 3, 4):
                    value = int.from_bytes(data[offset:offset + 4], "little")
                    if section == CHECKED:
                        self.words[start + offset] = value
                    elif value in self.restricted:
                        pointers[start + offset] = value
            elif line.startswith(CONTENTS_HEADER):
                section = line.removeprefix(CONTENTS_HEADER).removesuffix(":")
            elif line.startswith(DISASSEMBLY):
                section = line.removeprefix(DISASSEMBLY).removesuffix(":")
        self.symbols = [symbols[address] for address in sorted(symbols)]
        code = [symbol for symbol in self.symbols if symbol.function]
        loaded = set()
        for address, value, mnemonic, operands in used:
            function = preceding(code, address)
            # Outside a function, the disassembler decodes the literal words. A
            # function in assembly can have no size: it ends at the next symbol.
            if function and (address < function.address + function.size or (
                    not function.size and preceding(self.symbols, address) == function)):
                self.outside.append((address, "uses", value))
                if mnemonic == "l32r":
                    loaded.add(int(LITERAL_ADDRESS.match(operands)[1], 16))
        # The code that loads a literal word already has a reference.
        self.outside += [
            (address, "holds", value) for address, value in pointers.items() if address not in loaded]
        self.functions = [
            symbol for symbol in self.symbols if symbol.function and symbol.section == CHECKED]

    def decode_again(self, disassemble):
        """Correct the checked instructions that follow a padding byte.

        The assembler can put a padding byte after a jump or a return, to align a
        branch target. The disassembler reads the byte as the start of an
        instruction and shows the next instructions wrongly. A branch into the
        middle of a shown instruction finds this. `disassemble(start, end)` returns
        the `objdump` lines of the code from that branch target.

        That branch can itself be a wrong instruction. Its target is then not the
        start of an instruction, and the first decoding was right. So the check
        also keeps the direct calls and jumps of the first decoding.
        """
        for function in self.functions:
            end = function.address + function.size
            while True:
                shown = [address for address in self.instructions if function.address <= address < end]
                targets = {
                    int(match[1], 16) for address in shown
                    if BRANCH.match(self.instructions[address][0])
                    and (match := BRANCH_TARGET.search(self.instructions[address][1]))
                    and address < int(match[1], 16) < end}
                target = min(targets.difference(shown), default=None)
                if target is None:
                    break
                # The last instruction before the target holds the padding byte.
                padding = max(address for address in shown if address < target)
                for address in shown:
                    if address >= padding:
                        instruction = self.instructions.pop(address)
                        if DIRECT_JUMP.match(instruction[0]):
                            self.replaced[address] = instruction
                for line in disassemble(target, end):
                    if match := INSTRUCTION.match(line):
                        self.instructions[int(ADDRESS.match(line)[1], 16)] = (
                            match[1], (match[2] or "").strip())
                if target not in self.instructions:
                    raise StackError(f"objdump shows no instruction at {target:#x} of {function.name}")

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

    def function(self, address):
        """Return the checked function that holds `address`, if any."""
        function = preceding(self.functions, address)
        return function if function and address < function.address + function.size else None


def referred(mnemonic, operands):
    """Return the address that an instruction loads, calls or jumps to, if the text shows it."""
    if mnemonic == "l32r":
        match = LITERAL.match(operands)
        return int(match[2], 16) if match else None
    match = TARGET.match(operands) if DIRECT_JUMP.match(mnemonic) else None
    return int(match[1], 16) if match else None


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

    for function in firmware.functions:
        mnemonic, _ = firmware.instructions.get(function.address, ("", ""))
        if not mnemonic or RAW_BYTES.match(mnemonic):
            raise StackError(f"objdump shows no instruction of {function.name}")
    found = {}
    # The instructions that load each literal word of the section.
    loads = defaultdict(list)
    for address, (mnemonic, operands) in [
            *firmware.instructions.items(), *firmware.replaced.items()]:
        function = firmware.function(address)
        # Between the functions, the disassembler decodes the literal words.
        if not function or mnemonic != "l32r" and not DIRECT_JUMP.match(mnemonic):
            continue
        match = (LITERAL_ADDRESS if mnemonic == "l32r" else TARGET).match(operands)
        if not match:
            raise StackError(f"{function.name}: unknown instruction `{mnemonic} {operands}`")
        value = int(match[1], 16)
        if mnemonic != "l32r":
            if not permitted(value):
                found[function.name, value] = Reference(
                    function.name, address, "calls", value, firmware.describe(value))
        elif value in firmware.words:
            loads[value].append((function.name, address))
        elif section := firmware.section(value):
            # A load from an address in no section is a padding byte that decodes as `l32r`.
            found[function.name, value] = Reference(
                function.name, address, "loads", value, f"a literal in {section}")
    words = [address for address in firmware.words
             if not firmware.function(address) and not firmware.function(address + 3)]
    for literal in sorted({*words, *loads}):
        value = firmware.words[literal]
        if not permitted(value):
            for name, address in loads.get(literal) or [("a literal", literal)]:
                found.setdefault((name, value), Reference(
                    name, address, "loads", value, firmware.describe(value)))
    return list(found.values())


def check(firmware, chip, allowed):
    """Return `(report_lines, failed)`.

    An allow list entry matches a reference when the function name and the
    symbol name contain its texts.
    """
    if not firmware.functions or not firmware.words:
        raise StackError(f"objdump shows no function or no bytes of {CHECKED}")
    lines = [f"Flash cache: checked {len(firmware.functions)} functions of {CHECKED}"]
    used = []
    failed = 0
    outside = [
        Reference(firmware.describe(address), address, action, value, firmware.restricted[value])
        for address, action, value in firmware.outside]
    for reference in find_references(firmware, chip) + outside:
        entry = next(
            (entry for entry in allowed
             if entry["function"] in reference.function and entry["symbol"] in reference.symbol),
            None)
        text = (f"{reference.function} at {reference.address:#010x} "
                f"{reference.action} {reference.value:#010x}, {reference.symbol}")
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
            f"Error: {failed} wrong reference(s). A read of flash stops the board while a flash "
            f"cache is off. Move the constant to RAM, and the function to {CHECKED}. If the "
            f"reference is safe, add it to tools/ci/{ALLOW_LIST.name} with an issue and a reason.")
    return lines, bool(failed)


def allowed_references(chip, path=ALLOW_LIST, lock=ROOT / "Cargo.lock"):
    """Return the allow list entries of `chip`. Refuse an entry for another esp-hal version."""
    versions = [
        package["version"] for package in tomllib.loads(lock.read_text(encoding="utf-8"))["package"]
        if package["name"] == "esp-hal"]
    entries = load_allow_list(path, chip, FLASH, "chip", ALLOW_KEYS)
    for entry in entries:
        if [entry["esp_hal"]] != versions:
            raise StackError(
                f"{path.name}: the entry of `{entry['function']}` is for esp-hal {entry['esp_hal']}, "
                f"and Cargo.lock has {', '.join(versions)}. Read the function again as its reason "
                "says, then change `esp_hal`.")
    return entries


def read_firmware(objdump, elf):
    """Return the `Firmware` of an ELF."""
    headers = output(objdump, "-h", "-t", "--demangle", str(elf))
    # The debug sections have the address 0.
    loaded = [
        f"--section={match[1]}" for line in headers.splitlines()
        if (match := SECTION.match(line)) and int(match[2], 16) and int(match[3], 16)]
    firmware = Firmware((
        headers
        + output(objdump, "-s", *loaded, str(elf))
        + output(objdump, "-d", "--no-show-raw-insn", str(elf))
    ).splitlines())
    firmware.decode_again(lambda start, end: output(
        objdump, "-d", "--no-show-raw-insn", f"--section={CHECKED}",
        f"--start-address={start:#x}", f"--stop-address={end:#x}", str(elf)).splitlines())
    return firmware


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--objdump", required=True, help="the objdump of the Espressif binutils")
    parser.add_argument("--chip", required=True, choices=FLASH)
    parser.add_argument("elf", type=Path)
    options = parser.parse_args(arguments)
    try:
        allowed = allowed_references(options.chip)
        lines, failed = check(read_firmware(options.objdump, options.elf), options.chip, allowed)
    except (StackError, subprocess.CalledProcessError) as error:
        print(f"Error: {error}\n{getattr(error, 'stderr', '')}".rstrip(), file=sys.stderr)
        return 1
    print("\n".join(lines))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
