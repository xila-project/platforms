# A literal pool that follows the code of a Rust function and has no symbol of
# its own, as in the crate `network` of the WT32-SC01 Plus firmware
# (platforms#754). Its first bytes decode as ENTRY, which restarts the scan,
# and the next bytes decode as WSR.SCOMPARE1 and S32C1I. The function after
# the pool loads each word with L32R, so the atomics check of
# tools/dev/build_espressif_image.sh must not report them.
    .text
    .globl real_compare_and_set
    .type real_compare_and_set, @function
real_compare_and_set:
    entry a1, 32
    # 3 + 3 + 2 bytes: L32R needs a target on a word boundary.
    _nop
    _nop.n
.Lreal_use:
    wsr.scompare1 a2
    s32c1i a4, a2, 40
    ret
    .size real_compare_and_set, .-real_compare_and_set

    .balign 4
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
    .globl _RNvCs1_4pool5clone
    .type _RNvCs1_4pool5clone, @function
_RNvCs1_4pool5clone:
    entry a1, 32
    ret
    .size _RNvCs1_4pool5clone, .-_RNvCs1_4pool5clone

    # The pool: three words.
    .balign 4
.Lpool:
    entry a1, 32
    wsr.scompare1 a2
    s32c1i a4, a2, 28

    .balign 4
    .globl _RNvCs1_4pool5owner
    .type _RNvCs1_4pool5owner, @function
_RNvCs1_4pool5owner:
    entry a1, 32
    l32r a2, .Lpool
    l32r a3, .Lpool+4
    l32r a4, .Lpool+8
    ret
    .size _RNvCs1_4pool5owner, .-_RNvCs1_4pool5owner

    # Bytes outside each symbol that decode as L32R of the real pair. They
    # must not hide it.
    l32r a5, .Lreal_use
