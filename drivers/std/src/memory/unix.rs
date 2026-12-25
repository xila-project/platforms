//! Heap regions on Unix hosts, as anonymous private mappings.

use core::{ffi::c_void, mem::MaybeUninit, ptr::null_mut};

use libc::{
    _SC_PAGE_SIZE, MAP_ANONYMOUS, MAP_FAILED, MAP_PRIVATE, PROT_EXEC, PROT_NONE, PROT_READ,
    PROT_WRITE, mmap, mprotect, munmap, sysconf,
};
use memory::CapabilityFlags;

use super::round_page_size;

/// The addresses that a region reserves, so that it can grow in place. Linux
/// grows a mapping with `mremap` and reserves nothing. Other hosts put mappings
/// at random addresses, also directly behind the region. A reservation uses no
/// memory.
const RESERVED_SIZE: Option<usize> = if cfg!(target_os = "linux") {
    None
} else {
    Some(64 * 1024 * 1024 * 1024)
};

/// The size of the mapping of a region, with its reservation.
fn mapped_size(size: usize) -> usize {
    RESERVED_SIZE.map_or(size, |reserved| size.max(reserved))
}

pub fn get_page_size() -> usize {
    unsafe { sysconf(_SC_PAGE_SIZE) as usize }
}

pub unsafe fn map(
    size: usize,
    capabilities: CapabilityFlags,
) -> Option<&'static mut [MaybeUninit<u8>]> {
    unsafe {
        let page_size = get_page_size();
        let size = round_page_size(size, page_size);

        let capabilities = if capabilities.contains(CapabilityFlags::Executable) {
            PROT_READ | PROT_WRITE | PROT_EXEC
        } else {
            PROT_READ | PROT_WRITE
        };

        // Note: Removed MAP_32BIT to allow allocations anywhere in address space
        // This makes it much easier for mremap to expand regions in place
        let pointer = mmap(
            null_mut(),
            mapped_size(size),
            if RESERVED_SIZE.is_none() {
                capabilities
            } else {
                PROT_NONE
            },
            MAP_PRIVATE | MAP_ANONYMOUS,
            -1,
            0,
        );

        if pointer == MAP_FAILED {
            return None;
        }
        if RESERVED_SIZE.is_some() && mprotect(pointer, size, capabilities) != 0 {
            unmap(pointer.cast(), size);
            return None;
        }

        Some(core::slice::from_raw_parts_mut(
            pointer as *mut MaybeUninit<u8>,
            size,
        ))
    }
}

#[cfg(target_os = "linux")]
pub unsafe fn remap(slice: &mut &'static mut [MaybeUninit<u8>], new_size: usize) -> bool {
    unsafe {
        let page_size = get_page_size();
        let new_size = round_page_size(new_size, page_size);

        let old_size = slice.len();
        let old_ptr = slice.as_mut_ptr() as *mut c_void;

        // Use flags=0 to ensure the mapping does NOT move (required for heap consistency)
        let pointer = libc::mremap(old_ptr, old_size, new_size, 0);

        if pointer == MAP_FAILED {
            return false;
        }

        // Verify the pointer didn't move (should be guaranteed with flags=0)
        if pointer != old_ptr {
            // This should never happen with flags=0, but if it does, we have a serious problem
            // Try to unmap the new mapping and fail
            munmap(pointer, new_size);
            return false;
        }

        // Update the slice with the new size (pointer is the same)
        *slice = core::slice::from_raw_parts_mut(pointer as *mut MaybeUninit<u8>, new_size);
        true
    }
}

/// Gives access to more pages of the reservation. The address never changes.
#[cfg(not(target_os = "linux"))]
pub unsafe fn remap(slice: &mut &'static mut [MaybeUninit<u8>], new_size: usize) -> bool {
    let new_size = round_page_size(new_size, get_page_size());
    if new_size > mapped_size(slice.len()) {
        return false;
    }
    let start = slice.as_mut_ptr();
    // SAFETY: The new pages are in the reservation of this region, directly
    // behind its slice.
    unsafe {
        let end = start.add(slice.len()).cast();
        if mprotect(end, new_size - slice.len(), PROT_READ | PROT_WRITE) != 0 {
            return false;
        }
        *slice = core::slice::from_raw_parts_mut(start, new_size);
    }
    true
}

pub unsafe fn unmap(pointer: *mut MaybeUninit<u8>, size: usize) {
    unsafe {
        munmap(pointer as *mut c_void, mapped_size(size));
    }
}
