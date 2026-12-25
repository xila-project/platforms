# The good case of tools/ci/flash_cache_references.py: the checked code refers
# only to RAM, to the ROM and to checked code. The code outside the section
# refers to flash only after it resumes the cache.
    .set Cache_Suspend_DCache, 0x400018b4
    .set Cache_Resume_DCache, 0x400018c0

    .section .rodata.table, "a"
    .type start_table, @object
start_table:
    .word 1
    .size start_table, 4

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

    .section .rwtext.start, "ax"
    .balign 4
.Lsuspend:
    .word Cache_Suspend_DCache
.Lresume:
    .word Cache_Resume_DCache
.Lstart_table:
    .word start_table
    .type configure_cache, @function
configure_cache:
    entry a1, 32
    l32r a8, .Lsuspend
    callx8 a8
    l32r a8, .Lresume
    callx8 a8
    l32r a8, .Lstart_table
    l32i.n a2, a8, 0
    retw.n
    .size configure_cache, .-configure_cache
