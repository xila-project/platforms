# A Rust function followed by a static function that has no symbol of its own,
# as the linker can place it from the precompiled libraries of Espressif. The
# disassembler lists the code of the static function under the Rust symbol,
# past the size of that symbol. It starts with ENTRY, so the atomics check of
# tools/dev/build_espressif_image.sh must scan it and report the pair.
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
    # A static function of a library, without a symbol.
    .balign 4
    entry a1, 32
    wsr.scompare1 a2
    s32c1i a4, a2, 8
    ret

    # A C symbol that starts with `_R` and is not a Rust symbol. The pair lies
    # past its size, so the size limit of Rust symbols must not apply to it.
    .balign 4
    .globl _ResetVector
    .type _ResetVector, @function
_ResetVector:
    ret
    .size _ResetVector, .-_ResetVector
    .balign 4
    wsr.scompare1 a2
    s32c1i a4, a2, 12
    ret
