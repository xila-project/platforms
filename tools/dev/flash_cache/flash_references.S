# The bad case of tools/ci/flash_cache_references.py: the checked code reads a
# switch table in flash and calls code in RAM that the rule does not cover, also
# after a padding byte that hides both from the disassembler. Other code
# erases the flash, and two tables hold the address of the function that does it.
# No symbol here is global, so GNU ld accepts all of them.
    .section .rodata.switch, "a"
    .type switch_table, @object
switch_table:
    .word 1, 2, 3
    .size switch_table, 12

    .section .rwtext.checked.erase, "ax"
    .balign 4
.Lswitch_table:
    .word switch_table + 4
    .type erase_sector, @function
erase_sector:
    entry a1, 32
    l32r a8, .Lswitch_table
    l32i.n a2, a8, 0
    call8 unchecked_helper
    retw.n
    .size erase_sector, .-erase_sector

    .section .rwtext.helper, "ax"
    .balign 4
    .type unchecked_helper, @function
unchecked_helper:
    entry a1, 32
    retw.n
    .size unchecked_helper, .-unchecked_helper

    .section .rwtext.checked.padded, "ax"
    .balign 4
.Lhidden:
    .word switch_table + 8
    .type esp_rom_spiflash_erase_sector, @function
esp_rom_spiflash_erase_sector:
    entry a1, 32
    j .Lload
# Without this, the assembler aligns the target of the jump, and nothing is hidden.
    .begin no-transform
    .byte 0
.Lload:
    call8 unchecked_helper
    l32r a8, .Lhidden
    l32i.n a2, a8, 0
    retw.n
    .end no-transform
    .size esp_rom_spiflash_erase_sector, .-esp_rom_spiflash_erase_sector

    .section .rwtext.other, "ax"
    .balign 4
.Lerase:
    .word esp_rom_spiflash_erase_sector
    .type erase_from_other_code, @function
erase_from_other_code:
    entry a1, 32
    l32r a8, .Lerase
    callx8 a8
    retw.n
    .size erase_from_other_code, .-erase_from_other_code

    .section .rodata.functions, "a"
    .balign 4
    .type flash_table, @object
flash_table:
    .word esp_rom_spiflash_erase_sector
    .size flash_table, 4

    .section .data.functions, "aw"
    .balign 4
    .type ram_table, @object
ram_table:
    .word esp_rom_spiflash_erase_sector
    .size ram_table, 4
