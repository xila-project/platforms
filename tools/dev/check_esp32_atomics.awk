# Finds uses of the ESP32 compare-and-set instruction (S32C1I) in a firmware.
#
#   awk -v allowed=FUNCTION -f check_esp32_atomics.awk SYMBOLS DISASSEMBLY
#
# SYMBOLS is the output of `nm -S`. DISASSEMBLY is the output of
# `objdump -d --no-show-raw-insn`. The program prints one line for each
# problem and nothing when the firmware is correct.
#
# The compare-and-set instruction must not access PSRAM. The program looks for
# a write to SCOMPARE1 followed by S32C1I.
#
# The disassembler can mistake constants between functions for the
# instruction on its own: it decodes data that follows a function, up to the
# next symbol, as code. The program therefore ignores addresses past the size
# that the symbol table gives for a Rust function. It does not apply this to
# other symbols. The precompiled C libraries of Espressif have static
# functions without symbols, and real code follows the symbol that comes
# before them.
function hex(text,    value, index_, digit) {
    value = 0
    for (index_ = 1; index_ <= length(text); index_++) {
        digit = index("0123456789abcdef", substr(text, index_, 1)) - 1
        value = value * 16 + digit
    }
    return value
}
FNR == NR {
    if (NF == 4 && hex($2) > size[$4]) size[$4] = hex($2)
    next
}
/^[0-9a-f]+ <.*>:$/ {
    name = substr($2, 2, length($2) - 3)
    armed = 0
    limit = (name ~ /^_R/ && size[name]) ? hex($1) + size[name] : 0
    next
}
limit && $1 ~ /^[0-9a-f]+:$/ && hex(substr($1, 1, length($1) - 1)) >= limit { armed = 0; next }
name == "save_context" && $2 == "rsr.scompare1" { saves = 1 }
name == "restore_context" && $2 == "wsr.scompare1" { restores = 1 }
$2 == "wsr.scompare1" || $2 == "xsr.scompare1" { armed = 8; next }
$2 == "s32c1i" && armed > 0 { count[name]++ }
armed > 0 { armed-- }
END {
    if (!(allowed in count)) print "(no use in " allowed ")"
    for (name in count) {
        if (name == allowed) continue
        # Precompiled code: an interrupt that splits the compare-and-set pair
        # of any of these functions needs the interrupt context to preserve
        # SCOMPARE1.
        # The eloop functions of libwpa_supplicant use static data or
        # allocations from the internal Wi-Fi heap (platforms#208).
        # The stdio functions of the native SDK lock the FILE that the caller
        # passes: the linked C programs use the static standard streams in
        # internal memory, but a FILE from fopen can reach PSRAM through the
        # native heap, so the SDK must take software atomics to remove them
        # (platforms#209, core#1217).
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
