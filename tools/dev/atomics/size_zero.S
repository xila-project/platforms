# An assembly function typed @function without `.size`: its symbol has the
# size 0, so the symbol table does not give its code range. Precompiled
# assembly (interrupt vectors, context switches) often looks like this. The
# atomics check of tools/dev/build_espressif_image.sh must still report it.
    .text
    .globl unsized_compare_and_set
    .type unsized_compare_and_set, @function
unsized_compare_and_set:
    entry a1, 32
    wsr.scompare1 a2
    s32c1i a4, a2, 40
    ret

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
