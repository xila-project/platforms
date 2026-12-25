# Atomics filter of tools/dev/build_espressif_image.sh, run as
#   awk -v allowed=NAME -f esp32_atomics.awk SYMBOLS DISASSEMBLY
# where SYMBOLS is the `objdump -t` output and DISASSEMBLY the
# `objdump -d --no-show-raw-insn` output of one firmware ELF.
#
# It prints the functions that arm SCOMPARE1 (WSR.SCOMPARE1 or XSR.SCOMPARE1)
# and then use the ESP32 compare-and-set instruction S32C1I within the next
# eight instructions, except the function named by `allowed`. For each use in
# such a function, stderr gets the symbol, the addresses and the instructions,
# so that the log of a failed build shows the code without the firmware ELF.
#
# The disassembler also reads the literal pools and the data that the linker
# places after the code of a function, and these bytes can decode as the
# instructions on their own. platforms#479: esp-rtos 0.5.0 names its pool with
# `.literal idle_hook_fn`, and the pool bytes decoded as WSR.SCOMPARE1 +
# S32C1I under that label. The linked firmware ELF keeps no Xtensa property
# tables (no .xt.lit or .xt.prop section; checked with `objdump -h`), so the
# symbol table decides what is data: a run of the disassembly is skipped only
# when its label is known data, namely an object symbol (the O flag of
# `objdump -t`, for example `__INTERRUPTS`), a `sym_*` literal marker of
# xtensa-lx-rt, or one of the data labels listed below (`idle_hook_fn` is the
# `.literal` name that esp-rtos gives its pool). Every other run is scanned,
# including runs at unknown labels such as a named local label inside a
# function or a global function without `.type`: the worst case there is a
# visible false positive that fails the build. The window after a write to
# SCOMPARE1 also continues across such a label, so a label between the write
# and S32C1I does not hide the use. A data label that is not recognized is
# scanned, so a pool under a new name fails the CI job until its name is
# added to the list; the skipped runs and bytes are counted and reported on
# stderr.
#
# A literal pool can also follow the code of a function without a symbol of
# its own (platforms#754: 9 KB of the crate `network`, where some bytes
# decode as `entry a1` and restart the scan). The pool proves itself: L32R
# loads each of its words. A use outside the size of a function is ignored
# when its write to SCOMPARE1 or its S32C1I lies in a word that an L32R loads,
# because such bytes are data. Only an L32R inside the size of a function
# symbol counts. The size of a C function also holds padding and jump tables,
# and these bytes can decode as L32R. In the firmware of platforms#754, 156 of
# the 86,092 counted L32R point into the code of another function. Therefore a
# use inside the size of its own function is never ignored.
#
# Limit: a real use outside each size, in a function without a symbol or
# without a size, is ignored when such bytes point at it.
#
# Limit: a skipped run continues up to the next label. Code without a symbol
# that the linker places directly after a known data label is skipped with
# it. In the WT32-SC01 firmware every skipped run was checked to hold only
# pool data (the `sym_esp32_init` run covers about 11.8 KB).
#
# For a Rust symbol (a v0 mangled name, `_R` and a path tag) the symbol table
# also gives the size of the function, so only instructions inside that range
# count as code: bytes past the end belong to its pool or its data, up to an
# `entry a1` instruction. That instruction starts a windowed function without
# a symbol, so the rest of the run is code again. Limit: such a function
# without `entry a1` (hand-written assembly) is skipped there. The range does
# not apply to the other symbols, such as Rust
# functions without mangling (`__atomic_*`, `xila_*`) or C functions: their
# trailing pools and data are checked. This is deliberate: a mis-decoded
# constant there fails the build, which is the safe side. The precompiled C
# libraries of Espressif (Wi-Fi and PHY) have static functions without
# symbols, and the code of such a function follows the symbol that comes
# before it. The third operand of S32C1I is the byte offset of the access
# (0 to 1020, in steps of 4), not a shift, so the operand value cannot tell a
# real use from a mis-decoded pool constant.

# Whether the instruction of 3 bytes at `address` overlaps a literal word.
function is_literal(address) {
    return (int(address / 4) in literal) || (int((address + 2) / 4) in literal)
}

# A v0 mangled Rust name. A C symbol such as `_ResetVector` also starts with
# `_R`, but no path tag follows.
function is_rust_name(name) {
    return name ~ /^_R[CMXYNI]/
}

# A run is data, and skipped, only when its label is known data: an object
# symbol (the O flag), a `sym_*` literal marker, or one of the names below.
# A function flag or a Rust name always wins, so code is never skipped.
function is_data_label(name, address) {
    if (address in function_symbol) return 0
    if (is_rust_name(name)) return 0
    if (address in object_symbol) return 1
    if (name ~ /^sym_/) return 1
    if (name in data_label) return 1
    return 0
}

BEGIN {
    # Data labels of the firmware that carry no flag of their own: the
    # `.literal` name that esp-rtos 0.5.0 gives its pool, and the
    # linker-script markers that sit in the text section.
    data_label["idle_hook_fn"] = 1
    data_label["_rwtext_start"] = 1
    data_label["stack_guard_value"] = 1
}

# Parse a hexadecimal number; return -1 when the text is not all hex digits.
function hex_number(text,    index_, digit, value) {
    value = 0
    text = tolower(text)
    for (index_ = 1; index_ <= length(text); index_++) {
        digit = index("0123456789abcdef", substr(text, index_, 1))
        if (digit == 0) return -1
        value = value * 16 + digit - 1
    }
    return value
}

# First file: the symbol table of `objdump -t`. A typed symbol is
# VALUE FLAGS F/O SECTION SIZE NAME, for example
# 40080000 g     F .text  0000002a some_function
# 4037c044 g     O .rwtext 0000018c __INTERRUPTS
# Key the symbols and the code end by address, so that aliases of one
# function merge and two functions that share a name cannot extend each
# other's range. A size of 0 means that the size is unknown (an assembly
# function without `.size`): such a function gets no code end, so every byte
# of its run counts as code.
FNR == NR {
    if (NF >= 6 && ($3 == "F" || $3 == "O")) {
        address = hex_number($1)
        if (address >= 0) {
            if ($3 == "F") {
                function_symbol[address] = 1
                size = hex_number($5)
                if (size > 0 && (!(address in code_end) || address + size > code_end[address]))
                    code_end[address] = address + size
            } else {
                object_symbol[address] = 1
            }
        }
    }
    next
}

# Second file: the disassembly. A label line opens a run.
/^[0-9a-f]+ <.*>:$/ {
    # Close the previous run: when it was data, count its bytes up to here.
    if (skipping) skipped_bytes += hex_number($1) - previous_address
    name = substr($2, 2, length($2) - 3)
    start = hex_number($1)
    entry_again = ""
    history[FNR % 5] = $0
    history_line[FNR % 5] = FNR
    rust = is_rust_name(name)
    skipping = is_data_label(name, start)
    if (skipping) skipped_runs++
    previous_address = start
    # Only a data run or a function symbol ends the window after a write to
    # SCOMPARE1. A label without a function flag, such as a named local label
    # of the function, can sit between the write and S32C1I, so the window
    # continues across it, and the use counts for the label of the write.
    if (skipping || (start in function_symbol)) armed = 0
    # A local label, or a function symbol without a size, does not end the size
    # of the function that contains it.
    if (start in code_end) function_end = code_end[start]
    next
}
{
    address = hex_number(substr($1, 1, length($1) - 1))
    if (skipping) {
        # Data run (a literal pool or a marker): skip its bytes.
        skipped_bytes += address - previous_address
        previous_address = address
        next
    }
    history[FNR % 5] = $0
    history_line[FNR % 5] = FNR
    # A function without a symbol after a Rust function: scan it.
    if (rust && $2 == "entry" && $3 == "a1," && (start in code_end) && address >= code_end[start]) {
        rust = 0
        entry_again = $1
    }
    # Without a size, or for a symbol that is not Rust, every byte of the run
    # counts as code.
    in_code = (rust && (start in code_end)) ? address < code_end[start] : 1
    if ($2 == "l32r" && (start in code_end) && address < code_end[start])
        literal[int(hex_number($4) / 4)] = 1
    if (name == "save_context" && $2 == "rsr.scompare1") saves = 1
    if (name == "restore_context" && $2 == "wsr.scompare1") restores = 1
    if (($2 == "wsr.scompare1" || $2 == "xsr.scompare1") && in_code) {
        armed = 8
        armed_name = name
        armed_address = address
        # The report starts with the four lines before the write.
        instructions = ""
        for (line = FNR - 4; line <= FNR; line++)
            if (history_line[line % 5] == line) instructions = instructions "  " history[line % 5] "\n"
        place = sprintf("symbol at %x, ", start)
        if (!(start in code_end)) place = place "size unknown"
        else {
            place = place sprintf("%d bytes", code_end[start] - start)
            if (address >= code_end[start]) place = place ", write after its end"
            if (entry_again != "") place = place ", code again from `entry a1` at " entry_again
        }
        next
    }
    if (armed > 0) instructions = instructions "  " $0 "\n"
    # The words that L32R loads are known only at the end of the file.
    if ($2 == "s32c1i" && armed > 0 && in_code) {
        ++found
        use_name[found] = armed_name
        use_write[found] = armed_address
        use_access[found] = address
        use_sized[found] = address < function_end
        use_report[found] = "esp32_atomics: use in " armed_name " (" place ")\n" instructions
    }
    if (armed > 0) armed--
    previous_address = address
}
END {
    print "esp32_atomics: skipped " (skipped_runs + 0) " data runs, " \
        (skipped_bytes + 0) " bytes (known data label)" > "/dev/stderr"
    for (use = 1; use <= found; use++) {
        if (!use_sized[use] && (is_literal(use_write[use]) || is_literal(use_access[use]))) {
            ignored++
            continue
        }
        name = use_name[use]
        count[name]++
        uses[name] = uses[name] use_report[use]
    }
    print "esp32_atomics: ignored " (ignored + 0) " pairs in literal words" > "/dev/stderr"
    if (!(allowed in count)) print "(no use in " allowed ")"
    # `for (name in count)` has no defined order: sort the names, so that each
    # awk prints the same output.
    for (name in count) {
        for (position = ++names; position > 1 && sorted[position - 1] > name; position--)
            sorted[position] = sorted[position - 1]
        sorted[position] = name
    }
    for (position = 1; position <= names; position++) {
        name = sorted[position]
        if (name == allowed) continue
        # Precompiled code: an interrupt that splits the
        # compare-and-set pair of any of these functions needs the
        # interrupt context to preserve SCOMPARE1.
        # The eloop functions of libwpa_supplicant use static data
        # or allocations from the internal Wi-Fi heap (platforms#208).
        # The stdio functions of the native SDK lock the FILE that
        # the caller passes: the linked C programs use the static
        # standard streams in internal memory, but a FILE from
        # fopen can reach PSRAM through the native heap, so the SDK
        # must take software atomics to remove them (platforms#209,
        # core#1217).
        if (name ~ /^eloop_(destroy|lifecycle_lock|register_timeout_blocking|run|timeout_put)$/ ||
            name ~ /^(getc|getwc|ungetc|ungetwc)_unlocked$/) {
            precompiled = 1
        } else {
            print name
            printf "%s", uses[name] > "/dev/stderr"
        }
    }
    if (precompiled && !(saves && restores))
        print "(interrupt context does not save and restore SCOMPARE1)"
}
