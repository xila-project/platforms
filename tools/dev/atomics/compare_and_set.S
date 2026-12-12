# A real compare-and-set in function code: S32C1I with a byte offset of 40
# after WSR.SCOMPARE1. On Xtensa the third operand of S32C1I is the byte
# offset of the access (0 to 1020, in steps of 4), not a shift. The atomics
# check of tools/dev/build_espressif_image.sh must report this function.
    .text
    .globl real_compare_and_set
    .type real_compare_and_set, @function
real_compare_and_set:
    entry a1, 32
    wsr.scompare1 a2
    s32c1i a4, a2, 40
    ret
    .size real_compare_and_set, .-real_compare_and_set

# The one function the check allows to use the instruction.
    .balign 4
    .globl xila_esp32_hardware_compare_and_set
    .type xila_esp32_hardware_compare_and_set, @function
xila_esp32_hardware_compare_and_set:
    entry a1, 32
    wsr.scompare1 a3
    s32c1i a5, a3, 1020
    ret
    .size xila_esp32_hardware_compare_and_set, .-xila_esp32_hardware_compare_and_set
