//! Heap regions on Windows, as reserved addresses with committed pages.

use core::{ffi::c_void, mem::MaybeUninit, ptr::null};

use memory::CapabilityFlags;
use windows_sys::Win32::System::{
    Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READWRITE,
        PAGE_READWRITE, VirtualAlloc, VirtualFree, VirtualQuery,
    },
    SystemInformation::{GetSystemInfo, SYSTEM_INFO},
};

use super::round_page_size;

/// The addresses that a region reserves, so that it can grow in place. Windows
/// cannot extend an allocation. A reservation uses no memory.
const RESERVED_SIZE: usize = 64 * 1024 * 1024 * 1024;

pub fn get_page_size() -> usize {
    let mut information = SYSTEM_INFO::default();
    // SAFETY: The pointer can receive the information.
    unsafe { GetSystemInfo(&mut information) };
    information.dwPageSize as usize
}

pub unsafe fn map(
    size: usize,
    capabilities: CapabilityFlags,
) -> Option<&'static mut [MaybeUninit<u8>]> {
    let size = round_page_size(size, get_page_size());
    let protection = if capabilities.contains(CapabilityFlags::Executable) {
        PAGE_EXECUTE_READWRITE
    } else {
        PAGE_READWRITE
    };
    // SAFETY: Windows selects the address of the reservation. The commit is
    // inside it, and the slice covers only committed pages, which are zero.
    unsafe {
        let start = VirtualAlloc(null(), size.max(RESERVED_SIZE), MEM_RESERVE, protection);
        if start.is_null() {
            return None;
        }
        if VirtualAlloc(start, size, MEM_COMMIT, protection).is_null() {
            VirtualFree(start, 0, MEM_RELEASE);
            return None;
        }
        Some(core::slice::from_raw_parts_mut(start.cast(), size))
    }
}

/// Commits more pages of the reservation. The address never changes.
pub unsafe fn remap(slice: &mut &'static mut [MaybeUninit<u8>], new_size: usize) -> bool {
    let new_size = round_page_size(new_size, get_page_size());
    let start = slice.as_mut_ptr();
    let end = start.wrapping_add(slice.len()) as *const c_void;
    let additional = new_size - slice.len();
    let mut information = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: `VirtualQuery` accepts each address. The check keeps the commit
    // inside the reservation of this region.
    unsafe {
        let read = VirtualQuery(end, &mut information, size_of_val(&information));
        if read == 0
            || information.AllocationBase != start.cast()
            || information.State != MEM_RESERVE
            || information.RegionSize < additional
            || VirtualAlloc(end, additional, MEM_COMMIT, information.AllocationProtect).is_null()
        {
            return false;
        }
        *slice = core::slice::from_raw_parts_mut(start, new_size);
    }
    true
}

pub unsafe fn unmap(pointer: *mut MaybeUninit<u8>, _size: usize) {
    // SAFETY: The caller gives the start of a region and does not use it again.
    unsafe { VirtualFree(pointer.cast(), 0, MEM_RELEASE) };
}
