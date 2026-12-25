# The limits of the rule for literal words in the atomics check of
# tools/dev/build_espressif_image.sh. The instruction widths are fixed (the
# `_` prefix), so that each comment gives the offset from the last word
# boundary. Each loaded word differs, because the linker merges equal words.
#
# Reported: real_compare_and_set, split_compare_and_set and the two pairs
# beside a literal word. Not reported: the two pairs of bytes of which one
# instruction lies in a literal word.
    .text
    # A real pair in a function. Bytes in the size of another function decode
    # as L32R of its word.
    .globl real_compare_and_set
    .type real_compare_and_set, @function
real_compare_and_set:
    entry a1, 32                    # 0
    _nop                            # 3
    _nop.n                          # 6
.Lreal_write:
    wsr.scompare1 a2                # 8
    s32c1i a4, a2, 40               # 11
    _retw.n
    .size real_compare_and_set, .-real_compare_and_set

    # The same, with a local label between the write and S32C1I.
    .balign 4
    .globl split_compare_and_set
    .type split_compare_and_set, @function
split_compare_and_set:
    entry a1, 32                    # 0
    _nop                            # 3
    _nop.n                          # 6
    wsr.scompare1 a3                # 8
again:
    s32c1i a5, a3, 16               # 11
    _retw.n
    .size split_compare_and_set, .-split_compare_and_set

    # Data after RETW.N, inside the size of a C function, as padding or a jump
    # table can be: it decodes as L32R of both real pairs.
    .balign 4
    .globl sized_c_function
    .type sized_c_function, @function
sized_c_function:
    entry a1, 32
    _retw.n
    l32r a5, .Lreal_write
    l32r a6, split_compare_and_set + 8
    .size sized_c_function, .-sized_c_function

    # The one function the check allows to use the instruction.
    .balign 4
    .globl xila_esp32_hardware_compare_and_set
    .type xila_esp32_hardware_compare_and_set, @function
xila_esp32_hardware_compare_and_set:
    entry a1, 32
    wsr.scompare1 a3
    s32c1i a5, a3, 4
    _retw.n
    .size xila_esp32_hardware_compare_and_set, .-xila_esp32_hardware_compare_and_set

    # The cases below are outside each function size: a function without a
    # symbol follows a Rust function, and its ENTRY restarts the scan.

    # A real pair that ends directly before a literal word.
    .balign 4
    .globl _RNvCs1_6limits6before
    .type _RNvCs1_6limits6before, @function
_RNvCs1_6limits6before:
    entry a1, 32
    _retw.n
    .size _RNvCs1_6limits6before, .-_RNvCs1_6limits6before
    .balign 4
.Lfirst_pair:
    entry a1, 32                    # 0
    _nop                            # 3
    wsr.scompare1 a2                # 6
    s32c1i a4, a2, 8                # 9
.Lafter_access:                     # 12, a literal word
    _nop.n
    _nop.n

    # A real pair that starts directly after a literal word.
    .balign 4
    .globl _RNvCs1_6limits5after
    .type _RNvCs1_6limits5after, @function
_RNvCs1_6limits5after:
    entry a1, 32
    _retw.n
    .size _RNvCs1_6limits5after, .-_RNvCs1_6limits5after
    .balign 4
    entry a1, 32                    # 0
    _nop                            # 3
    _nop.n                          # 6
.Lbefore_write:                     # 8, a literal word
    _nop.n
    _retw.n
    wsr.scompare1 a2                # 12
    s32c1i a4, a2, 12               # 15

    # Only the write lies in a literal word.
    .balign 4
    .globl _RNvCs1_6limits5write
    .type _RNvCs1_6limits5write, @function
_RNvCs1_6limits5write:
    entry a1, 32
    _retw.n
    .size _RNvCs1_6limits5write, .-_RNvCs1_6limits5write
    .balign 4
.Lonly_write_start:
    entry a1, 32                    # 0
    _nop                            # 3
    _nop.n                          # 6
    wsr.scompare1 a2                # 8, in the literal word at 8
    _nop                            # 11
    s32c1i a4, a2, 20               # 14

    # Only the last byte of S32C1I lies in a literal word.
    .balign 4
    .globl _RNvCs1_6limits6access
    .type _RNvCs1_6limits6access, @function
_RNvCs1_6limits6access:
    entry a1, 32
    _retw.n
    .size _RNvCs1_6limits6access, .-_RNvCs1_6limits6access
    .balign 4
.Lonly_access_start:
    entry a1, 32                    # 0
    _nop.n                          # 3
    _nop.n                          # 5
    wsr.scompare1 a2                # 7
    s32c1i a4, a2, 24               # 10, its last byte at 12
    _nop                            # 13

    # The function that loads the literal words.
    .balign 4
    .globl _RNvCs1_6limits6loader
    .type _RNvCs1_6limits6loader, @function
_RNvCs1_6limits6loader:
    entry a1, 32
    l32r a2, .Lafter_access
    l32r a3, .Lbefore_write
    l32r a4, .Lonly_write_start + 8
    l32r a5, .Lonly_access_start + 12
    _retw.n
    .size _RNvCs1_6limits6loader, .-_RNvCs1_6limits6loader

    # Bytes outside each function size that decode as L32R of the first of
    # these real pairs. They must not hide it.
    l32r a5, .Lfirst_pair + 8
