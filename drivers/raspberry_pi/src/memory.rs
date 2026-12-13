//! The Cortex-M heap manager of `drivers/shared`, over the main SRAM of the
//! RP2350.

pub use drivers_shared::heap::MemoryManager;

#[macro_export]
macro_rules! instantiate_global_allocator {
    ($manager:expr) => {
        $crate::memory_exported::instantiate_global_allocator!($manager);
    };
    () => {
        pub static __DRIVERS_RASPBERRY_PI_MEMORY_ALLOCATOR: $crate::memory::MemoryManager =
            $crate::memory::MemoryManager::new();

        $crate::memory_exported::instantiate_global_allocator!(
            &__DRIVERS_RASPBERRY_PI_MEMORY_ALLOCATOR
        );
    };
}

pub use instantiate_global_allocator;
