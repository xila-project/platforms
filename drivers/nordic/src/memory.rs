//! The Cortex-M heap manager of `drivers/shared`. The nRF52840 SRAM is
//! addressed identically for instructions and data, so every block is
//! executable (see [`crate::executable_memory`]).

pub use drivers_shared::heap::MemoryManager;

#[macro_export]
macro_rules! instantiate_global_allocator {
    ($manager:expr) => {
        $crate::memory_exported::instantiate_global_allocator!($manager);
    };
    () => {
        pub static __DRIVERS_NORDIC_MEMORY_ALLOCATOR: $crate::memory::MemoryManager =
            $crate::memory::MemoryManager::new();

        $crate::memory_exported::instantiate_global_allocator!(&__DRIVERS_NORDIC_MEMORY_ALLOCATOR);
    };
}

pub use instantiate_global_allocator;
