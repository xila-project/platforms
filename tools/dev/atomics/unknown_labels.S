# Runs at labels that carry no function flag must still be scanned: a global
# function without `.type` (no F flag in the symbol table) and a named local
# label inside a typed function (the disassembler opens a run at it). A named
# local label between the write to SCOMPARE1 and S32C1I must not end the
# window. Each case holds a real compare-and-set pair, so the atomics check of
# tools/dev/build_espressif_image.sh must report all three.
    .text
    # The one function the check allows to use the instruction.
    .globl xila_esp32_hardware_compare_and_set
    .type xila_esp32_hardware_compare_and_set, @function
xila_esp32_hardware_compare_and_set:
    entry a1, 32
    wsr.scompare1 a3
    s32c1i a5, a3, 4
    ret
    .size xila_esp32_hardware_compare_and_set, .-xila_esp32_hardware_compare_and_set

    .balign 4
    # A global function without `.type`: its symbol has no F flag.
    .globl untyped_compare_and_set
untyped_compare_and_set:
    entry a1, 32
    wsr.scompare1 a2
    s32c1i a4, a2, 8
    ret

    .balign 4
    .globl typed_compare_and_set
    .type typed_compare_and_set, @function
typed_compare_and_set:
    entry a1, 32
    ret
    # A named local label inside the function: the compare-and-set after it
    # must still be found.
retry:
    wsr.scompare1 a2
    s32c1i a4, a2, 12
    ret
    .size typed_compare_and_set, .-typed_compare_and_set

    .balign 4
    .globl split_compare_and_set
    .type split_compare_and_set, @function
split_compare_and_set:
    entry a1, 32
    wsr.scompare1 a2
    # A named local label between the write and the compare-and-set: the use
    # counts for the function that wrote SCOMPARE1.
again:
    s32c1i a4, a2, 16
    ret
    .size split_compare_and_set, .-split_compare_and_set
