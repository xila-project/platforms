//! Heap over the internal SRAM, and over the external SDRAM with the `sdram`
//! feature.
//!
//! The internal SRAM is the first region: it holds every allocation that needs
//! execution, and the small allocations. Allocations of
//! [`LARGE_ALLOCATION_THRESHOLD`] bytes or more take the SDRAM first, because
//! the SDRAM is slower than the internal SRAM.

use memory::{CapabilityFlags, RegionDescriptor, RegionManager};

const REGION_COUNT: usize = if cfg!(feature = "sdram") { 2 } else { 1 };
#[cfg(feature = "sdram")]
const LARGE_ALLOCATION_THRESHOLD: usize = 4096;
const INTERNAL_REGION: usize = 0;
#[cfg(feature = "sdram")]
const EXTERNAL_REGION: usize = 1;

pub type MemoryManager = RegionManager<REGION_COUNT>;

pub const fn new_memory_manager() -> MemoryManager {
    // The region does not offer direct memory access: the data cache covers
    // SRAM1 and SRAM2. To add it, give the heap a region that is not cached:
    // an area that the memory protection unit marks so, or a pool in the DTCM.
    let internal =
        RegionDescriptor::new(CapabilityFlags::Executable.union(CapabilityFlags::AlwaysAccessible));
    #[cfg(not(feature = "sdram"))]
    {
        RegionManager::new([internal], None)
    }
    #[cfg(feature = "sdram")]
    {
        // The memory protection unit marks the SDRAM as not executable. The
        // data cache covers it, so it offers no direct memory access either.
        let external = RegionDescriptor::new(CapabilityFlags::AlwaysAccessible);
        RegionManager::new([internal, external], Some(LARGE_ALLOCATION_THRESHOLD))
    }
}

/// Gives the internal SRAM to the heap.
///
/// # Safety
///
/// `[start, start + size)` must be RAM that nothing else uses.
pub unsafe fn initialize_internal_region(
    manager: &MemoryManager,
    start: *mut u8,
    size: usize,
) -> bool {
    // SAFETY: the caller owns the range.
    unsafe { manager.init_region(INTERNAL_REGION, start, size) }
}

/// Gives the external SDRAM to the heap.
///
/// # Safety
///
/// The SDRAM controller must be initialized, and `[start, start + size)` must
/// be SDRAM that nothing else uses.
#[cfg(feature = "sdram")]
pub unsafe fn initialize_external_region(
    manager: &MemoryManager,
    start: *mut u8,
    size: usize,
) -> bool {
    // SAFETY: the caller owns the range.
    unsafe { manager.init_region(EXTERNAL_REGION, start, size) }
}

#[macro_export]
macro_rules! instantiate_global_allocator {
    () => {
        pub static __DRIVERS_STMICROELECTRONICS_MEMORY_ALLOCATOR: $crate::memory::MemoryManager =
            $crate::memory::new_memory_manager();

        $crate::memory_exported::instantiate_global_allocator!(
            &__DRIVERS_STMICROELECTRONICS_MEMORY_ALLOCATOR
        );
    };
}

pub use instantiate_global_allocator;
