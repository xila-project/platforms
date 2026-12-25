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
/// Core will have this function (<https://github.com/xila-project/core/issues/1526>).
/// Remove this copy in the relock that brings it: two copies do not link.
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Copies "Xila" to a buffer of 8 bytes and tells the function its `size`.
    fn copy(size: usize) -> ([u8; 8], usize) {
        let mut buffer = [b'#'; 8];
        // SAFETY: The source is a C string, and each `size` is at most 8.
        let length = unsafe { lv_strlcpy(buffer.as_mut_ptr().cast(), c"Xila".as_ptr(), size) };
        (buffer, length)
    }

    #[test]
    fn a_text_is_copied_or_cut_and_always_has_an_end() {
        assert_eq!(copy(8), (*b"Xila\0###", 4));
        assert_eq!(copy(5), (*b"Xila\0###", 4));
        assert_eq!(copy(4), (*b"Xil\0####", 4));
        assert_eq!(copy(1), (*b"\0#######", 4));
        assert_eq!(copy(0), (*b"########", 4));
    }
}
