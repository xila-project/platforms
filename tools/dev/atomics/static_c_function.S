# A C symbol followed by a static function that has no symbol of its own, as in
# the precompiled Wi-Fi and PHY libraries of Espressif. The disassembler lists
# the code of the static function under the symbol before it, past the size
# of that symbol. It holds a real compare-and-set pair, so the atomics check
# of tools/dev/build_espressif_image.sh must report it: the size limit applies
# to Rust symbols only.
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
    .globl c_library_function
    .type c_library_function, @function
c_library_function:
    entry a1, 32
    ret
    .size c_library_function, .-c_library_function
    # A static function of the same object, without a symbol.
    .balign 4
    entry a1, 32
    wsr.scompare1 a2
    s32c1i a4, a2, 8
    ret
