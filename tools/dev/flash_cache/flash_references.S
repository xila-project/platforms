# The bad case of tools/ci/flash_cache_references.py: the checked code reads a
# switch table in flash, and calls code in RAM that the rule does not cover. The
# code outside the section reads the table before it resumes the cache, and
# erases the flash. No symbol here is global, so GNU ld accepts all of them.
    .set Cache_Suspend_DCache, 0x400018b4
    .set Cache_Resume_DCache, 0x400018c0
    .set esp_rom_spiflash_erase_sector, 0x400009fc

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

    .balign 4
.Lsuspend:
    .word Cache_Suspend_DCache
.Lresume:
    .word Cache_Resume_DCache
.Ltable:
    .word switch_table
.Lerase:
    .word esp_rom_spiflash_erase_sector
    .type map_memory, @function
map_memory:
    entry a1, 32
    l32r a8, .Lsuspend
    callx8 a8
    l32r a9, .Ltable
    l32i.n a2, a9, 0
    l32r a8, .Lresume
    callx8 a8
    retw.n
    .size map_memory, .-map_memory

    .balign 4
    .type erase_from_other_code, @function
erase_from_other_code:
    entry a1, 32
    l32r a8, .Lerase
    callx8 a8
    retw.n
    .size erase_from_other_code, .-erase_from_other_code
