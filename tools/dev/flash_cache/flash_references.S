# The bad case of tools/ci/flash_cache_references.py: the checked code reads a
# switch table in flash, and calls code in RAM that the rule does not cover. No
# symbol here is global, so GNU ld accepts both.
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
