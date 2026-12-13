use core::{cell::RefCell, mem::MaybeUninit, ptr::NonNull};
use embassy_sync::blocking_mutex::CriticalSectionMutex;
use linked_list_allocator::Heap;
use memory::{CapabilityFlags, Layout, ManagerTrait};

/// Fixed-region memory manager for Cortex-M bare-metal using `linked_list_allocator`.
///
/// It manages one region of SRAM. On the supported chips (nRF52840, RP2350), the
/// SRAM is addressed identically for instructions and data, so every block is
/// executable, DMA-capable and always accessible.
pub struct MemoryManager {
    heap: CriticalSectionMutex<RefCell<Heap>>,
}

unsafe impl Send for MemoryManager {}
unsafe impl Sync for MemoryManager {}

impl Default for MemoryManager {
    fn default() -> Self {
        Self::new()
    }
}

impl MemoryManager {
    /// Create a new uninitialized `MemoryManager`.
    pub const fn new() -> Self {
        Self {
            heap: CriticalSectionMutex::new(RefCell::new(Heap::empty())),
        }
    }

    /// Initialize the managed heap region with a raw memory pointer and length.
    ///
    /// # Safety
    /// The caller must ensure that `start` points to valid, unaliased memory of at least
    /// `size` bytes and is properly aligned.
    pub unsafe fn init(&self, start: *mut u8, size: usize) {
        self.heap.lock(|heap| {
            unsafe { heap.borrow_mut().init(start, size) };
        });
    }

    /// Initialize the managed heap region from a static mutable slice.
    pub fn init_from_slice(&self, slice: &'static mut [MaybeUninit<u8>]) {
        let size = slice.len();
        let ptr = slice.as_mut_ptr() as *mut u8;
        unsafe { self.init(ptr, size) };
    }
}

impl ManagerTrait for MemoryManager {
    unsafe fn allocate(
        &self,
        capabilities: CapabilityFlags,
        layout: Layout,
    ) -> Option<NonNull<u8>> {
        let supported = CapabilityFlags::Executable
            | CapabilityFlags::DirectMemoryAccess
            | CapabilityFlags::AlwaysAccessible;
        if !supported.contains(capabilities) {
            return None;
        }

        self.heap
            .lock(|heap| heap.borrow_mut().allocate_first_fit(layout).ok())
    }

    unsafe fn deallocate(&self, pointer: NonNull<u8>, layout: Layout) {
        self.heap.lock(|heap| {
            unsafe { heap.borrow_mut().deallocate(pointer, layout) };
        });
    }

    fn get_used(&self) -> usize {
        self.heap.lock(|heap| heap.borrow().used())
    }

    fn get_free(&self) -> usize {
        self.heap.lock(|heap| heap.borrow().free())
    }

    fn get_page_size(&self) -> usize {
        // Cortex-M has no hardware MMU page translation for RAM;
        // minimum word alignment for memory operations is 4 bytes.
        4
    }
}

#[cfg(all(test, not(target_os = "none")))]
mod tests {
    use super::*;
    use std::boxed::Box;

    fn test_manager() -> MemoryManager {
        let manager = MemoryManager::new();
        manager.init_from_slice(Box::leak(Box::<[u8]>::new_uninit_slice(128 * 1024)));
        manager
    }

    testing_support::implement_memory_manager_tests!(
        [#[test]], test_manager(),
        capabilities = CapabilityFlags::Executable
            | CapabilityFlags::DirectMemoryAccess
            | CapabilityFlags::AlwaysAccessible
    );
}
