# A literal pool with a `.literal` label, as esp-rtos 0.5.0 creates it in
# src/task/xtensa.rs (`.literal idle_hook_fn, ...`): the symbol has the size 0
# and no function flag, and the linker merges the `.literal` section into
# `.text`, so the disassembler opens a run at the label and decodes the pool
# bytes as instructions. Here they decode as WSR.SCOMPARE1 followed by
# S32C1I with a byte offset of 28, the same bytes as the real pair of
# real_compare_and_set below. The atomics check of
# tools/dev/build_espressif_image.sh must skip the run as data and report
# the real pair only (platforms#479).
    .text
    .globl real_compare_and_set
    .type real_compare_and_set, @function
real_compare_and_set:
    entry a1, 32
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
    .globl _RNvCs1_4pool5owner
    .type _RNvCs1_4pool5owner, @function
_RNvCs1_4pool5owner:
    entry a1, 32
    ret
    .size _RNvCs1_4pool5owner, .-_RNvCs1_4pool5owner
    # The literal pool of the function, named by a `.literal` label. Its
    # first six bytes decode as WSR.SCOMPARE1 a2 + S32C1I a4, a2, 28.
    .literal idle_hook_fn, 0x42130c20
    .section .literal
    .byte 0xe2, 0x07
    .section .text
