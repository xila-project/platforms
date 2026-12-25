/* Link a case at the addresses of the ESP32. The two rules are those of esp-hal
   (`esp_hal_checks.x`). GNU ld applies them to global symbols only, so
   `flash_references.S` links without an error. */
SECTIONS {
  . = 0x3f400020;
  .rodata : { *(.rodata .rodata.*) }
  . = 0x3ffb0000;
  .data : { *(.data .data.*) }
  . = 0x40080400;
  .rwtext.checked : { *(.rwtext.checked.*) }
  .rwtext : { *(.rwtext.*) }
  /DISCARD/ : { *(.xtensa.info) *(.xt.prop*) *(.xt.lit*) }
}
NOCROSSREFS_TO(.rodata .rwtext.checked)
NOCROSSREFS_TO(.rwtext .rwtext.checked)
