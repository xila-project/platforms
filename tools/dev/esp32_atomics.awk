# Atomics filter of tools/dev/build_espressif_image.sh, run as
#   awk -v allowed=NAME -f esp32_atomics.awk SYMBOLS DISASSEMBLY
# where SYMBOLS is the `objdump -t` output and DISASSEMBLY the
# `objdump -d --no-show-raw-insn` output of one firmware ELF.
#
# It prints the functions that arm SCOMPARE1 (WSR.SCOMPARE1 or XSR.SCOMPARE1)
# and then use the ESP32 compare-and-set instruction S32C1I within the next
# eight instructions, except the function named by `allowed`.
#
# The disassembler also reads the literal pools and the data that the linker
# places after the code of a function, and these bytes can decode as the
# instructions on their own. platforms#479: esp-rtos 0.5.0 names its pool with
# `.literal idle_hook_fn`, and the pool bytes decoded as WSR.SCOMPARE1 +
# S32C1I under that label. The linked firmware ELF keeps no Xtensa property
# tables (no .xt.lit or .xt.prop section; checked with `objdump -h`), so the
# symbol table decides what is code: a run of the disassembly is scanned only
# when its label has the function flag (F of `objdump -t`), or is a Rust
# symbol (a name that starts with `_R`, the v0 mangling), or is one of the
# known assembly labels below. Any other label (a `.literal` name, a `sym_*`
# linker marker, a data table) opens a data run: its bytes are skipped,
# counted and reported on stderr. The limit of that rule: a function without
# any symbol that directly follows such a data label is skipped with it. In
# this firmware every compiler-emitted function carries the F flag or a `_R`
# name and the precompiled libraries keep a local symbol per function, so
# the skipped runs hold pools and linker markers only; the skipped byte count
# in the build log shows if that ever changes.
#
# For a Rust symbol the symbol table also gives the size of the function, so
# only instructions inside that range count as code: bytes past the end
# belong to its pool or its data. The range does not apply to the other
# function symbols, such as Rust functions without mangling (`__atomic_*`,
# `xila_*`) or C functions: their trailing pools and data are checked. This
# is deliberate: a mis-decoded constant there fails the build, which is the
# safe side. The precompiled C libraries of Espressif (Wi-Fi and PHY) have
# static functions without symbols, and the code of such a function follows
# the symbol that comes before it. The third operand of S32C1I is the byte
# offset of the access (0 to 1020, in steps of 4), not a shift, so the operand
# value cannot tell a real use from a mis-decoded pool constant.

# Known assembly labels that hold code but carry no function flag: the
# exception vectors and stubs of the Xtensa runtime, and the ROM helpers of
# newlib. Assembler offset aliases (`name-0x18c`) point into a function and
# are scanned as well.
function is_code_label(name, address) {
    if (address in function_symbol) return 1
    if (name ~ /^_R/) return 1
    if (name in assembly_label) return 1
    if (name ~ /-0x[0-9a-f]+$/) return 1
    return 0
}

BEGIN {
    assembly_label[".RestoreContext"] = 1
    assembly_label[".HandleException"] = 1
    assembly_label["_AllocAException"] = 1
    assembly_label[".AllocAException"] = 1
    assembly_label["__memcpy_aux"] = 1
    assembly_label["__memset_aux"] = 1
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

# First file: the symbol table of `objdump -t`. A function symbol is
# VALUE FLAGS F SECTION SIZE NAME, for example
# 40080000 g     F .text  0000002a some_function
# Key the code end by address, so that aliases of one function merge and two
# functions that share a name cannot extend each other's range. A size of 0
# means that the size is unknown (an assembly function without `.size`, an
# interrupt vector): such a function gets no code end, so every byte of its
# run counts as code.
FNR == NR {
    if ($3 == "F" && NF >= 6) {
        address = hex_number($1)
        size = hex_number($5)
        if (address >= 0) {
            function_symbol[address] = 1
            if (size > 0 && (!(address in code_end) || address + size > code_end[address]))
                code_end[address] = address + size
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
    rust = (name ~ /^_R/)
    scanning = is_code_label(name, start)
    if (scanning) {
        skipping = 0
    } else {
        skipping = 1
        skipped_runs++
    }
    previous_address = start
    armed = 0
    next
}
{
    address = hex_number(substr($1, 1, length($1) - 1))
    if (skipping) {
        # Data run (a literal pool or a linker marker): skip its bytes.
        skipped_bytes += address - previous_address
        previous_address = address
        next
    }
    # Without a size, or for a symbol that is not Rust, every byte of the run
    # counts as code.
    in_code = (rust && (start in code_end)) ? address < code_end[start] : 1
    if (name == "save_context" && $2 == "rsr.scompare1") saves = 1
    if (name == "restore_context" && $2 == "wsr.scompare1") restores = 1
    if (($2 == "wsr.scompare1" || $2 == "xsr.scompare1") && in_code) { armed = 8; next }
    if ($2 == "s32c1i" && armed > 0 && in_code) count[name]++
    if (armed > 0) armed--
    previous_address = address
}
END {
    print "esp32_atomics: skipped " (skipped_runs + 0) " data runs, " \
        (skipped_bytes + 0) " bytes (label without a function flag or _R name)" > "/dev/stderr"
    if (!(allowed in count)) print "(no use in " allowed ")"
    for (name in count) {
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
        }
    }
    if (precompiled && !(saves && restores))
        print "(interrupt context does not save and restore SCOMPARE1)"
}
