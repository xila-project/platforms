//! Memory protection unit and caches of the Cortex-M7.
//!
//! The default memory map of the Cortex-M7 allows speculative reads in the
//! external memory areas. A speculative read of an area without a memory, such
//! as the NOR and PSRAM banks of the FMC or the memory-mapped QUADSPI area
//! here, can stall the bus. The SDRAM area is device memory by default: it is
//! neither cached nor open to unaligned accesses.
//!
//! A region without access also covers the 32 KiB of reserved addresses below
//! the internal SRAM. A main stack at the bottom of the SRAM grows down into
//! this region: an overflow then causes a fault at the first write, for any
//! stack frame smaller than 32 KiB.
//!
//! With the `code_store` feature, one more region opens the part of the QUADSPI area
//! that holds programs, while the peripheral is in memory-mapped mode.

use cortex_m::{
    asm,
    peripheral::{MPU, Peripherals},
};

const ENABLE: u32 = 1 << 0;
const DEFAULT_MAP_FOR_PRIVILEGED_CODE: u32 = 1 << 2;

/// Fields of the region attribute and size register.
const NEVER_EXECUTE: u32 = 1 << 28;
#[cfg(feature = "sdram")]
const FULL_ACCESS: u32 = 0b011 << 24;
/// Normal memory, write-back, write and read allocate.
#[cfg(feature = "sdram")]
const CACHED: u32 = (0b001 << 19) | (1 << 17) | (1 << 16);
const REGION_ENABLE: u32 = 1 << 0;
#[cfg(feature = "code_store")]
const READ_ONLY: u32 = 0b110 << 24;
/// Normal memory, write-through.
#[cfg(feature = "code_store")]
const READ_CACHED: u32 = 1 << 17;
/// The region of the code window. It has priority over the regions with a lower
/// number.
#[cfg(feature = "code_store")]
const CODE_WINDOW: u32 = 4;

/// Start of the internal SRAM of the STM32F7.
const SRAM: u32 = 0x2000_0000;
/// Base 2 logarithm of the size of the stack guard region.
const STACK_GUARD_BITS: u32 = 15;
/// Size of the guard region below the SRAM, which a main stack overflow hits.
pub const STACK_GUARD_SIZE: usize = 1 << STACK_GUARD_BITS;

/// Size field of a region of `2^bits` bytes.
const fn size(bits: u32) -> u32 {
    (bits - 1) << 1
}

/// # Safety
///
/// `base` must be aligned to the size of the region, and `attributes` must not
/// take away an access that the running code needs.
unsafe fn set_region(protection: &mut MPU, number: u32, base: u32, attributes: u32) {
    // SAFETY: the caller checked the region.
    unsafe {
        protection.rnr.write(number);
        protection.rbar.write(base);
        protection.rasr.write(attributes | REGION_ENABLE);
    }
}

/// Protects the external memory areas and the addresses below the SRAM, then
/// enables the caches.
///
/// `sdram_bits` is the base 2 logarithm of the SDRAM size.
///
/// No driver uses direct memory access. A driver that does must maintain the
/// data cache, or keep its buffers in an area that is not cached.
///
/// Call once, at the start, before anything uses the external memories.
pub fn initialize(#[cfg(feature = "sdram")] sdram_bits: u32) {
    // SAFETY: the start of the firmware owns the core peripherals.
    let mut core = unsafe { Peripherals::steal() };
    asm::dmb();
    // SAFETY: the regions cover external memory, which nothing uses yet, and
    // reserved addresses.
    unsafe {
        core.MPU.ctrl.write(0);
        // NOR and PSRAM banks of the FMC, and memory-mapped QUADSPI, 256 MiB
        // each: no access.
        set_region(&mut core.MPU, 0, 0x6000_0000, NEVER_EXECUTE | size(28));
        set_region(&mut core.MPU, 1, 0x9000_0000, NEVER_EXECUTE | size(28));
        #[cfg(feature = "sdram")]
        set_region(
            &mut core.MPU,
            2,
            0xC000_0000,
            NEVER_EXECUTE | FULL_ACCESS | CACHED | size(sdram_bits),
        );
        // Reserved addresses below the SRAM: no access.
        set_region(
            &mut core.MPU,
            3,
            SRAM - (1 << STACK_GUARD_BITS),
            NEVER_EXECUTE | size(STACK_GUARD_BITS),
        );
        core.MPU
            .ctrl
            .write(ENABLE | DEFAULT_MAP_FOR_PRIVILEGED_CODE);
    }
    asm::dsb();
    asm::isb();
    core.SCB.enable_icache();
    core.SCB.enable_dcache(&mut core.CPUID);
}

/// Lets the processor read and run `2^bits` bytes at `address`.
///
/// `address` must be aligned to this size. The memory must be ready for reads until
/// [`close_code_window`].
#[cfg(feature = "code_store")]
pub(crate) fn open_code_window(address: u32, bits: u32) {
    // SAFETY: only the code window uses this region, on one thread.
    let mut core = unsafe { Peripherals::steal() };
    // Complete the start of the memory-mapped mode first.
    asm::dsb();
    // SAFETY: the caller checked the alignment. The region only adds an access.
    unsafe {
        set_region(
            &mut core.MPU,
            CODE_WINDOW,
            address,
            READ_ONLY | READ_CACHED | size(bits),
        );
    }
    asm::dsb();
    asm::isb();
}

/// Refuses each access to the code window, also the speculative ones.
#[cfg(feature = "code_store")]
pub(crate) fn close_code_window() {
    // SAFETY: only the code window uses this region, on one thread. The code that
    // calls this is not in the window.
    unsafe {
        let core = Peripherals::steal();
        asm::dsb();
        core.MPU.rnr.write(CODE_WINDOW);
        core.MPU.rasr.write(0);
    }
    asm::dsb();
    asm::isb();
}

/// Drops the cached copies of a range of the code window.
#[cfg(feature = "code_store")]
pub(crate) fn invalidate_code(address: usize, length: usize) {
    /// Data cache line of the Cortex-M7.
    const LINE: usize = 32;

    // SAFETY: the operations have no effect on other data: no line of the window is
    // modified, because the region is read-only.
    let mut core = unsafe { Peripherals::steal() };
    // `cortex-m` counts the lines from the length only. Give it whole lines, or it
    // misses the last one of a range that does not start at a line
    // (https://github.com/rust-embedded/cortex-m/issues/708).
    let start = address & !(LINE - 1);
    let end = (address + length).next_multiple_of(LINE);
    core.SCB
        .clean_invalidate_dcache_by_address(start, end - start);
    core.SCB.invalidate_icache();
}

/// Drops the cached copies of all memories. Modified data is written first.
#[cfg(feature = "code_store")]
pub(crate) fn invalidate_caches() {
    // SAFETY: the operations keep the data of each memory.
    let mut core = unsafe { Peripherals::steal() };
    core.SCB.clean_invalidate_dcache(&mut core.CPUID);
    core.SCB.invalidate_icache();
}
