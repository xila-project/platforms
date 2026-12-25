# Link a case like the firmware: the `.literal` input sections are merged
# into the `.text` output section, and the Xtensa property tables are dropped.
# The linked firmware ELF has no .xt.lit or .xt.prop section, so the
# disassembler decodes the pool bytes as instructions.
SECTIONS {
  . = 0x42000000;
  .text : { *(.text) *(.literal) *(.text.*) *(.literal.*) }
  /DISCARD/ : { *(.xtensa.info) *(.xt.prop) *(.xt.lit) }
}
