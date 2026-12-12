# Bytes of a literal pool, which the linker places after the code of the
# function: the disassembler reads them as WSR.SCOMPARE1 followed by S32C1I
# with a byte offset of 28. They are past the end of the function's code (the
# size in the symbol table of this Rust function), so the atomics check of
# tools/dev/build_espressif_image.sh must ignore them. The previous filter
# counted every S32C1I with an operand of 31 or less, so it reported this
# pool as an offender.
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
    .globl _RNvCs1_4pool5owner
    .type _RNvCs1_4pool5owner, @function
_RNvCs1_4pool5owner:
    entry a1, 32
    ret
    .size _RNvCs1_4pool5owner, .-_RNvCs1_4pool5owner
    # The literal pool of _RNvCs1_4pool5owner, after its code.
    .balign 4
    .byte 0x20, 0x0c, 0x13    # wsr.scompare1 a2
    .byte 0x42, 0xe2, 0x07    # s32c1i a4, a2, 28
