"""List the asynchronous bodies that a linked firmware image holds more than once.

`copied_asynchronous_bodies.py BOARD` reads the debug information of the firmware
ELF that the board build wrote. `size_budgets.toml` gives the path of this file.
The compiler generates the code of an `async fn` in each crate that awaits it,
and it often places this code in the caller. A symbol table does not show such a
copy. The debug information has one entry for each function and one entry for
each inlined call, with their address ranges.

Each row gives the number of copies of one body and the bytes that remain when
its largest copy is removed from the sum. This number is an estimate of the
bytes that one shared copy saves. A copy includes the code that the compiler
placed in it, so a body and a body that it awaits can both count the same bytes.
The last line counts each byte one time.

The list does not contain:

- the code that drops the state of a body;
- a `poll` function that is not written as an asynchronous function or block;
- copies of a body that have different generic parameters: each has its own row.

Two versions of one crate have the same path, so their bodies are in one row.

The script prints the list and adds it to the GitHub job summary. The list has no
limit. The script fails only when it cannot read the image. It reads 32-bit ELF
files with the little-endian order and debug information (`debug = true` in the
Cargo profile). It reads only the compile units of Rust, which have DWARF version 4.
"""

import argparse
import os
from pathlib import Path
import re
import struct
import sys

from size_report import firmware_elf, load_budgets

COMPILE_UNIT, SUBPROGRAM, INLINED = 0x11, 0x2E, 0x1D
# An entry with one of these tags is a part of the path of a function: a function,
# a namespace, a structure, an enumeration or a union.
NAMED = {SUBPROGRAM, 0x39, 0x13, 0x04, 0x17}
READ = NAMED | {INLINED, COMPILE_UNIT}

NAME, LOW, HIGH, LANGUAGE, ORIGIN, SPECIFICATION, RANGES = 0x03, 0x11, 0x12, 0x13, 0x31, 0x47, 0x55
WANTED = {NAME, LOW, HIGH, LANGUAGE, ORIGIN, SPECIFICATION, RANGES}
RUST = 0x1C

ADDRESS, STRING, STRING_OFFSET = 0x01, 0x08, 0x0E
# DW_FORM values with a fixed number of bytes.
FIXED = {
    ADDRESS: 4, 0x05: 2, 0x06: 4, 0x07: 8, 0x0B: 1, 0x0C: 1, STRING_OFFSET: 4, 0x10: 4, 0x11: 1,
    0x12: 2, 0x13: 4, 0x14: 8, 0x17: 4, 0x19: 0, 0x20: 8,
}
# DW_FORM values that hold a LEB128 number, and blocks with a size of 1, 2 or 4 bytes.
VARIABLE = {0x0D, 0x0F, 0x15}
BLOCKS = {0x0A: 1, 0x03: 2, 0x04: 4}
# References that start at the compile unit and not at the section.
UNIT_REFERENCES = {0x11, 0x12, 0x13, 0x14, 0x15}

ASYNCHRONOUS_BODY = re.compile(r"\{async_(?:fn|block|closure)#\d+\}")
SHOWN = 10


class ImageError(Exception):
    """The image is not usable."""


def variable(data, position):
    """Read one unsigned LEB128 number. Return it and the next position."""
    result = shift = 0
    while True:
        byte = data[position]
        position += 1
        result |= (byte & 0x7F) << shift
        if byte < 0x80:
            return result, position
        shift += 7


def text_at(data, position):
    return data[position:data.index(b"\0", position)].decode("utf-8", "replace")


def read_sections(image):
    """Return the debug sections and the address ranges of the executable code."""
    if image[:4] != b"\x7fELF" or image[4] != 1 or image[5] != 1:
        raise ImageError("the image is not a 32-bit little-endian ELF file")
    table = struct.unpack_from("<I", image, 32)[0]
    entry_size, count, names = struct.unpack_from("<HHH", image, 46)
    headers = [struct.unpack_from("<IIIIII", image, table + index * entry_size) for index in range(count)]
    sections, code = {}, []
    for name, _, flags, address, offset, size in headers:
        if flags & 4 and size:  # SHF_EXECINSTR
            code.append((address, address + size))
        label = text_at(image, headers[names][4] + name)
        if label.startswith(".debug_"):
            sections[label] = image[offset:offset + size]
    if ".debug_info" not in sections:
        raise ImageError("the image has no debug information")
    return sections, code


def read_abbreviations(data, position):
    """Return `code: (tag, has_children, attributes, fixed_size)`.

    `fixed_size` is `None` when an attribute has a variable size.
    """
    table = {}
    while True:
        code, position = variable(data, position)
        if code == 0:
            return table
        tag, position = variable(data, position)
        children = data[position] == 1
        position += 1
        attributes = []
        while True:
            attribute, position = variable(data, position)
            form, position = variable(data, position)
            if attribute == form == 0:
                break
            attributes.append((attribute, form))
        sizes = [FIXED.get(form) for _, form in attributes]
        table[code] = (tag, children, attributes, None if None in sizes else sum(sizes))


def skip(data, position, form):
    """Return the position after a value."""
    if form in FIXED:
        return position + FIXED[form]
    if form in VARIABLE:
        return variable(data, position)[1]
    if form in (0x09, 0x18):  # DW_FORM_block, DW_FORM_exprloc
        size, position = variable(data, position)
        return position + size
    if form == STRING:
        return data.index(b"\0", position) + 1
    if form in BLOCKS:
        start = position + BLOCKS[form]
        return start + int.from_bytes(data[position:start], "little")
    raise ImageError(f"the debug information uses the unknown form {form:#x}")


def value(data, position, form):
    """Return an address, a constant, an offset or a reference as a number."""
    if form in FIXED:
        return int.from_bytes(data[position:position + FIXED[form]], "little")
    return variable(data, position)[0]


def range_list(data, position, base):
    """Return the address ranges of a range list."""
    result = []
    while True:
        start, end = struct.unpack_from("<II", data, position)
        position += 8
        if start == end == 0:
            return result
        if start == 0xFFFFFFFF:
            base = end
        elif start < end:
            result.append((base + start, base + end))


def read_functions(sections):
    """Return `(entries, code)`.

    `entries` maps the position of a named entry to `(parent, name, reference)`.
    `code` holds `(reference, ranges)` for each function and each inlined call
    with code.
    """
    data, abbreviations = sections[".debug_info"], sections[".debug_abbrev"]
    entries, code, tables = {}, [], {}
    end = 0
    while end < len(data):
        start = end
        length, version, table_position = struct.unpack_from("<IHI", data, start)
        end = start + 4 + length
        if version != 4:
            continue
        if table_position not in tables:
            tables[table_position] = read_abbreviations(abbreviations, table_position)
        table = tables[table_position]
        position, unit_low = start + 11, 0
        parents, parent = [], None
        while position < end:
            entry = position
            number, position = variable(data, position)
            if number == 0:
                parent = parents.pop() if parents else None
                continue
            tag, children, attributes, fixed_size = table[number]
            if children:
                parents.append(parent)
            if tag not in READ and fixed_size is not None:
                position += fixed_size
                continue
            found = {}
            for attribute, form in attributes:
                if attribute in WANTED:
                    found[attribute] = (position, form)
                position = skip(data, position, form)
            if tag not in READ:
                continue
            low = value(data, *found[LOW]) if LOW in found else None
            if tag == COMPILE_UNIT:
                if LANGUAGE not in found or value(data, *found[LANGUAGE]) != RUST:
                    break
                unit_low = low or 0
                continue
            reference = found.get(ORIGIN) or found.get(SPECIFICATION)
            if reference:
                reference = value(data, *reference) + (start if reference[1] in UNIT_REFERENCES else 0)
            if tag in NAMED:
                name = None
                if NAME in found:
                    place, form = found[NAME]
                    if form == STRING_OFFSET:
                        name = text_at(sections[".debug_str"], value(data, place, form))
                    else:
                        name = text_at(data, place)
                entries[entry] = (parent, name, reference)
                if children:
                    parent = entry
            if tag in (SUBPROGRAM, INLINED):
                ranges = []
                if RANGES in found:
                    ranges = range_list(sections[".debug_ranges"], value(data, *found[RANGES]), unit_low)
                elif low is not None and HIGH in found:
                    high = value(data, *found[HIGH])
                    ranges = [(low, high if found[HIGH][1] == ADDRESS else low + high)]
                if ranges:
                    code.append((entry if tag == SUBPROGRAM else reference, ranges))
    return entries, code


def body_name(entries, position):
    """Return the path of an asynchronous body, or `None` for another function.

    An entry without a name refers to its declaration.
    """
    parts = []
    while position in entries:
        parent, name, reference = entries[position]
        if name is None and reference is not None:
            position = reference
            continue
        if not parts and not ASYNCHRONOUS_BODY.match(name or ""):
            return None
        parts.append(name or "?")
        position = parent
    return "::".join(reversed(parts)) or None


def union(ranges):
    """Return the number of bytes in at least one of the ranges."""
    total, last = 0, 0
    for start, end in sorted(ranges):
        start = max(start, last)
        if end > start:
            total += end - start
            last = end
    return total


def copied_bodies(sections, code_sections):
    """Return `(rows, total)`, the largest row first.

    A row is `(avoidable_bytes, copies, all_bytes, name)`. `total` counts each
    avoidable byte one time.
    """
    entries, code = read_functions(sections)
    names, bodies = {}, {}
    for reference, ranges in code:
        if reference not in names:
            names[reference] = body_name(entries, reference)
        if names[reference] is None:
            continue
        # The linker removes a function but keeps its entry, with the address 0.
        linked = [
            (start, end) for start, end in ranges
            if any(first <= start and end <= last for first, last in code_sections)
        ]
        copies = bodies.setdefault(names[reference], [])
        # A linker that merges identical functions gives them one address.
        if linked and linked not in copies:
            copies.append(linked)
    if not any(bodies.values()):
        # Every firmware has some. The compiler can change the names of the entries.
        raise ImageError("the debug information names no asynchronous body")
    rows, avoidable = [], []
    for name, copies in bodies.items():
        if len(copies) < 2:
            continue
        copies.sort(key=lambda ranges: (-union(ranges), ranges))
        sizes = [union(ranges) for ranges in copies]
        rows.append((sum(sizes[1:]), len(copies), sum(sizes), name))
        avoidable += [item for ranges in copies[1:] for item in ranges]
    rows.sort(key=lambda row: (-row[0], row[3]))
    return rows, union(avoidable)


def report(rows, total):
    lines = [f"{'avoidable':>9}  {'copies':>6}  {'all':>8}  asynchronous body"]
    lines += [f"{avoidable:>9,}  {copies:>6}  {size:>8,}  {name}" for avoidable, copies, size, name in rows[:SHOWN]]
    lines.append(f"Bodies with more than one copy: {len(rows)}. Avoidable code: {total:,} bytes.")
    return "\n".join(lines)


def main(arguments=None):
    boards = load_budgets()
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("board", choices=boards, help="the identifier of the board in size_budgets.toml")
    parser.add_argument("--elf", type=Path, help="another linked image, with debug information")
    options = parser.parse_args(arguments)
    board = boards[options.board]
    elf = options.elf or firmware_elf(board, os.environ.get("CARGO_TARGET_DIR", "target"))
    try:
        text = report(*copied_bodies(*read_sections(elf.read_bytes())))
    except (ImageError, OSError) as error:
        print(f"Error: {elf}: {error}", file=sys.stderr)
        return 1
    except (struct.error, LookupError, ValueError) as error:
        print(f"Error: {elf}: the debug information is not readable ({error!r})", file=sys.stderr)
        return 1
    print(text)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with Path(summary).open("a", encoding="utf-8") as file:
            file.write(f"## Asynchronous bodies with more than one copy: {board['name']}\n\n```text\n{text}\n```\n\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
