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
