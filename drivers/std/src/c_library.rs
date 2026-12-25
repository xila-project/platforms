//! C symbols that the graphics library of Core refers to on Windows.
//!
//! The linker of Windows requires each symbol, also in functions that nothing
//! calls. The linkers of the other hosts remove these functions first.

use core::{
    ffi::{CStr, c_char},
    ptr::copy_nonoverlapping,
};

// The headers of Microsoft define `vsnprintf` inline. This library gives the
// symbol to C code that declares the function itself.
#[link(name = "legacy_stdio_definitions")]
unsafe extern "C" {}

/// Copies `source` and its end to a buffer of `size` bytes, and cuts it if it is
/// too long. Returns the length of `source`.
///
/// # Safety
///
/// `source` is a C string and `destination` has room for `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn lv_strlcpy(
    destination: *mut c_char,
    source: *const c_char,
    size: usize,
) -> usize {
    // SAFETY: The copy and the end of the string stay in the `size` bytes.
    unsafe {
        let length = CStr::from_ptr(source).count_bytes();
        if size > 0 {
            let copied = length.min(size - 1);
            copy_nonoverlapping(source, destination, copied);
            *destination.add(copied) = 0;
        }
        length
    }
}
