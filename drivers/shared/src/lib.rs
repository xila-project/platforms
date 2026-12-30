#![no_std]

#[cfg(test)]
extern crate std;

extern crate alloc;

use alloc::boxed::Box;
use core::{alloc::Layout, mem::MaybeUninit, ptr::NonNull};

pub mod devices;
pub mod executor;
#[cfg(feature = "cortex-m-heap")]
pub mod heap;
#[cfg(feature = "log-ring")]
pub mod log_ring;
#[cfg(feature = "long-poll-log")]
pub mod long_polls;
#[cfg(feature = "root-file-system")]
pub mod root_file_system;
pub mod serial_console;
pub mod stack;
#[cfg(feature = "root-file-system")]
pub mod standard_devices;

#[cfg(feature = "improv")]
pub mod improv;

/// Reserve a box, or return `OutOfMemory` without a panic. `Box::write` then moves the
/// value into it.
pub fn try_box_uninit<T>() -> io_error::Result<Box<MaybeUninit<T>>> {
    const { assert!(size_of::<T>() != 0) };
    // SAFETY: the size of the layout is not zero.
    let pointer = unsafe { alloc::alloc::alloc(Layout::new::<T>()) };
    let pointer = NonNull::new(pointer.cast()).ok_or(io_error::Kind::OutOfMemory)?;
    // SAFETY: the global allocator, which `Box` also uses, gave this pointer for the layout
    // of `T`. `MaybeUninit<T>` has the same layout and needs no initialization.
    Ok(unsafe { Box::from_raw(pointer.as_ptr()) })
}
