# The good case of tools/ci/flash_cache_references.py: the checked code refers
# only to RAM, to the ROM and to checked code.
    .section .data.state, "aw"
    .type ram_state, @object
ram_state:
    .word 0
    .size ram_state, 4

    .section .rwtext.checked.suspend, "ax"
    .balign 4
.Lstate:
    .word ram_state
.Lrom_function:
    .word 0x40009a14
    .type suspend_cache, @function
suspend_cache:
    entry a1, 32
    l32r a8, .Lstate
    l32r a9, .Lrom_function
    callx8 a9
    call8 resume_cache
    retw.n
    .size suspend_cache, .-suspend_cache

    .balign 4
    .type resume_cache, @function
resume_cache:
    entry a1, 32
    retw.n
    .size resume_cache, .-resume_cache

# The bytes after the padding are from `esp_rom_spiflash_read` of the ESP32. The
# disassembler reads the padding as code, and then shows two `l32r` that do not exist.
    .balign 4
    .type padded, @function
padded:
    entry a1, 32
    j .Lend
    .byte 0
    memw
    _l32i a11, a8, 0
    _movi a12, 1
    slli a12, a12, 29
    or a11, a11, a12
    memw
.Lend:
    retw.n
    .size padded, .-padded
