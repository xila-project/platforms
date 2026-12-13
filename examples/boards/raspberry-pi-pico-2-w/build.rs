//! Generates the linker memory regions and layout constants from nanoflash,
//! and places the boot block that the RP2350 boot ROM looks for.

use std::{
    env, fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// All the SRAM of the RP2350: the 512 KiB of the striped banks 0 to 7 and
/// the two 4 KiB banks 8 and 9 that follow them.
const RAM_SIZE: u64 = 520 * 1024;

fn main() {
    let crash_record_size = if env::var_os("CARGO_FEATURE_CRASH_REPORT").is_some() {
        256
    } else {
        0
    };
    nanoflash::build::Build::layout("layout.toml")
        .memory("RAM", 0x2000_0000, RAM_SIZE - crash_record_size)
        .generate()
        .unwrap_or_else(|error| panic!("cannot generate the board layout: {error}"));
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("missing OUT_DIR"));
    // The boot ROM accepts an image only if an IMAGE_DEF block (which
    // embassy-rp puts in `.start_block`) starts in the first 4 KiB of the
    // flash: place it right after the vector table. This script comes before
    // `link.x`, so that `_stext` is set before the `PROVIDE` of cortex-m-rt.
    write_script(
        &out,
        "raspberry_pi_boot.x",
        r#"SECTIONS
{
  .start_block : ALIGN(4)
  {
    __start_block_addr = .;
    KEEP(*(.start_block));
  } > FLASH
} INSERT AFTER .vector_table;
_stext = ADDR(.start_block) + SIZEOF(.start_block);
"#,
    );
    println!("cargo:rustc-link-arg-bins=-Tlink.x");
    write_script(
        &out,
        "raspberry_pi_extra.x",
        r#"_heap_end = ORIGIN(RAM) + LENGTH(RAM) - 32K;
/* The 32 KiB stack ends where the heap ends. cortex-m-rt writes this limit to
   MSPLIM at reset, so an overflow faults instead of writing over the heap.
   Coroutine stacks come from the heap, below this limit: platforms#483. */
_stack_end = _heap_end;
MEMORY
{
  CRASH_RECORD (rwx) : ORIGIN = ORIGIN(RAM) + LENGTH(RAM), LENGTH = CRASH_RECORD_SIZE
}
SECTIONS
{
  .crash_record (NOLOAD) :
  {
    KEEP(*(.crash_record));
  } > CRASH_RECORD
}
ASSERT(__start_block_addr < ORIGIN(FLASH) + 4K, "the IMAGE_DEF block must start in the first 4 KiB of the flash");
"#,
    );
    println!("cargo:rustc-link-arg-bins=--defsym=CRASH_RECORD_SIZE={crash_record_size}");
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let epoch = env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or_else(|| {
            println!("cargo:rerun-if-changed=src");
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs())
        });
    println!("cargo:rustc-env=XILA_BUILD_EPOCH={epoch}");
}

/// Writes a linker script to `out` and passes it to the linker.
fn write_script(out: &Path, name: &str, text: &str) {
    let path = out.join(name);
    fs::write(&path, text).unwrap_or_else(|error| panic!("cannot write {name}: {error}"));
    println!("cargo:rustc-link-arg-bins=-T{}", path.display());
}
