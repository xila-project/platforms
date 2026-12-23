//! WASM Memory Manager using Linked List Allocator
//!
//! This module provides a memory manager for WASM targets that uses the `linked_list_allocator`
//! crate to manage heap memory. The implementation uses an `Inner` struct to encapsulate the heap
//! and its state, ensuring thread safety through `CriticalSectionMutex`.
//! The heap is initialized immediately in the constructor, ensuring it's ready for use.
//!
//! # Examples
//!
//! ## Using external heap memory (initialized immediately):
//! ```rust
//! use drivers::wasm::memory::MemoryManager;
//!
//! static mut CUSTOM_HEAP: [u8; 2 * 1024 * 1024] = [0; 2 * 1024 * 1024]; // 2MB
//!
//! unsafe {
//!     let heap_ref = core::ptr::addr_of_mut!(CUSTOM_HEAP).as_mut().unwrap();
//!     let manager = MemoryManager::new(heap_ref); // Heap is ready immediately
//! }
//! ```
//!
//! ## Using the convenience function for custom size:
//! ```rust
//! use drivers::wasm::memory::create_memory_manager_with_size;
//!
//! static mut HEAP: [u8; 4096] = [0; 4096];
//!
//! unsafe {
//!     let heap_ref = core::ptr::addr_of_mut!(HEAP).as_mut().unwrap();
//!     let manager = create_memory_manager_with_size(heap_ref); // Heap is ready immediately
//! }
//! ```
//!
//! ## Using the default heap (easiest approach):
//! ```rust
//! use drivers::wasm::memory::create_default_memory_manager;
//!
//! let manager = create_default_memory_manager(); // Uses 1MB default heap, ready immediately
//! ```
use core::{cell::RefCell, ptr::NonNull};

use embassy_sync::blocking_mutex::CriticalSectionMutex;
use linked_list_allocator::Heap;
use memory::{Layout, ManagerTrait, utilities::round_to_page_size};
use memory_exported::CapabilityFlags;

use core::arch::wasm32::memory_grow;

unsafe extern "C" {
    static mut __heap_base: u8;
}

const fn get_heap_start() -> *mut u8 {
    &raw mut __heap_base
}

const PAGE_SIZE: usize = 65536;

/// The free bytes that the heap keeps after each allocation.
///
/// The browser gives more memory only when the heap asks for it, and
/// [`ManagerTrait::get_free`] counts the memory that the heap already has. Core
/// refuses a graphics call when less than 16 KiB is free (`RESERVED_BYTES` in
/// its `graphics::call`), so a heap that grows only after a failed allocation
/// stops applications while the browser still has memory
/// (xila-project/applications#646).
const FREE_RESERVE: usize = 16 * 1024;

struct Inner {
    /// The linked list allocator heap
    heap: Heap,
    /// Flag indicating if the heap has been initialized
    is_initialized: bool,
}

impl Inner {
    unsafe fn expand(&mut self, new_size: usize) -> Option<usize> {
        let new_size_rounded = round_to_page_size(new_size, PAGE_SIZE)?;
        let delta_page_count = new_size_rounded / PAGE_SIZE;

        if memory_grow::<0>(delta_page_count) == usize::MAX {
            return None; // failed to grow memory
        }

        Some(new_size_rounded)
    }

    /// Allocates, then grows the heap when less than [`FREE_RESERVE`] is free.
    unsafe fn allocate(&mut self, layout: Layout) -> Option<NonNull<u8>> {
        let pointer = unsafe { self.allocate_first_fit(layout) }?;
        // When the browser refuses, the allocation is still valid and
        // `get_free` reports the low memory.
        if self.heap.free() < FREE_RESERVE
            && let Some(size) = unsafe { self.expand(FREE_RESERVE) }
        {
            unsafe { self.heap.extend(size) };
        }
        Some(pointer)
    }

    unsafe fn allocate_first_fit(&mut self, layout: Layout) -> Option<NonNull<u8>> {
        if !self.is_initialized {
            unsafe {
                let new_size = self.expand(layout.size())?;
                self.heap.init(get_heap_start(), new_size);
            }
            self.is_initialized = true;
        }

        if let Ok(pointer) = self.heap.allocate_first_fit(layout) {
            return Some(pointer);
        }

        // If allocation fails, try to expand the heap
        unsafe {
            let new_size = self.expand(layout.size())?;
            self.heap.extend(new_size);
        }

        self.heap.allocate_first_fit(layout).ok()
    }
}

pub struct MemoryManager(CriticalSectionMutex<RefCell<Inner>>);

// Safety: We ensure thread safety through CriticalSectionMutex
unsafe impl Send for MemoryManager {}
unsafe impl Sync for MemoryManager {}

impl Default for MemoryManager {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryManager {
    /// Create a new MemoryManager using the provided memory
    /// The heap is initialized immediately with the provided memory
    pub const fn new() -> Self {
        MemoryManager(CriticalSectionMutex::new(RefCell::new(Inner {
            heap: Heap::empty(),
            is_initialized: false, // This will be initialized later
        })))
    }
}

impl ManagerTrait for MemoryManager {
    unsafe fn allocate(
        &self,
        capabilities: CapabilityFlags,
        layout: Layout,
    ) -> Option<NonNull<u8>> {
        if !CapabilityFlags::AlwaysAccessible.contains(capabilities) {
            return None;
        }

        self.0
            .lock(|inner| unsafe { inner.borrow_mut().allocate(layout) })
    }

    unsafe fn deallocate(&self, pointer: core::ptr::NonNull<u8>, layout: memory::Layout) {
        self.0
            .lock(|inner| unsafe { inner.borrow_mut().heap.deallocate(pointer, layout) });
    }

    fn get_used(&self) -> usize {
        self.0.lock(|inner| {
            let inner = inner.borrow();
            inner.heap.used()
        })
    }

    fn get_free(&self) -> usize {
        self.0.lock(|inner| {
            let inner = inner.borrow();
            inner.heap.free()
        })
    }
}

#[macro_export]
macro_rules! instantiate_global_allocator {
    () => {
        static __MEMORY_MANAGER: $crate::memory::MemoryManager =
            $crate::memory::MemoryManager::new();

        $crate::memory_exported::instantiate_global_allocator!(&__MEMORY_MANAGER);
    };
}
pub use instantiate_global_allocator;

#[cfg(test)]
mod tests {
    instantiate_global_allocator!();

    use super::*;
    use alloc::boxed::Box;

    fn test_manager() -> MemoryManager {
        // The wasm-bindgen harness owns the global heap. Give each test an
        // independent region large enough to run the suite without growing it.
        let backing = Box::leak(Box::<[u8]>::new_uninit_slice(2 * 1024 * 1024));
        let mut heap = Heap::empty();
        heap.init_from_slice(backing);
        MemoryManager(CriticalSectionMutex::new(RefCell::new(Inner {
            heap,
            is_initialized: true,
        })))
    }

    #[wasm_bindgen_test::wasm_bindgen_test]
    fn the_growing_heap_keeps_the_free_reserve() {
        // The size of a small LVGL object. 1 MiB of them makes the heap grow
        // several times.
        const SIZE: usize = 200;
        let manager = memory::global_manager();
        let total = manager.get_total_size();
        let mut blocks = alloc::vec::Vec::new();
        for _ in 0..1024 * 1024 / SIZE {
            blocks.push(Box::<[u8]>::new_uninit_slice(SIZE));
            assert!(
                manager.get_free() >= FREE_RESERVE,
                "{} bytes free",
                manager.get_free()
            );
        }
        assert!(manager.get_total_size() > total);
    }

    testing_support::implement_memory_manager_tests!(
        [#[wasm_bindgen_test::wasm_bindgen_test]], test_manager(),
        capabilities = CapabilityFlags::AlwaysAccessible
    );
}
