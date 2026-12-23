//! Stack high-water measurement. Fill the unused part of a stack with a
//! pattern at start-up. The lowest word that no longer holds the pattern later
//! shows how deep the stack went.
//!
//! The result is an estimate. A frame can reserve words that it never writes,
//! and a stack word can hold the pattern by chance.

use core::ptr;

/// The word that fills unused stack memory.
const PATTERN: u32 = 0xa5c3_9e71;

/// Fills the words of `bottom..end` with the pattern, except the word at
/// `skip`, such as a stack guard.
///
/// # Safety
///
/// `bottom` is a word-aligned address. `bottom..end` is writable memory that no
/// live value uses.
pub unsafe fn paint(bottom: usize, end: usize, skip: Option<usize>) {
    for address in (bottom..end).step_by(size_of::<u32>()) {
        if Some(address) != skip {
            // SAFETY: the caller owns this aligned and unused word.
            unsafe { ptr::with_exposed_provenance_mut::<u32>(address).write_volatile(PATTERN) };
        }
    }
}

/// Returns the address of the lowest word of `bottom..end` that no longer holds
/// the pattern, or `end` when every word still holds it. The word at `skip` is
/// ignored.
///
/// # Safety
///
/// `bottom` is a word-aligned address. `bottom..end` is readable memory.
pub unsafe fn lowest_changed_word(bottom: usize, end: usize, skip: Option<usize>) -> usize {
    (bottom..end)
        .step_by(size_of::<u32>())
        .find(|&address| {
            Some(address) != skip
                // SAFETY: the caller made this aligned word readable. Read it
                // without creating a reference to the stack.
                && unsafe { ptr::with_exposed_provenance::<u32>(address).read_volatile() }
                    != PATTERN
        })
        .unwrap_or(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_lowest_changed_word_and_keeps_the_skipped_word() {
        let mut words = [1_u32; 8];
        let bottom = words.as_mut_ptr().expose_provenance();
        let end = bottom + size_of_val(&words);
        let guard = Some(bottom);

        // SAFETY: `words` is aligned memory that this test owns.
        unsafe {
            paint(bottom, end, guard);
            assert_eq!(lowest_changed_word(bottom, end, guard), end);
            assert_eq!(lowest_changed_word(bottom, end, None), bottom);

            let changed = bottom + 5 * size_of::<u32>();
            ptr::with_exposed_provenance_mut::<u32>(changed).write_volatile(0);
            assert_eq!(lowest_changed_word(bottom, end, guard), changed);
        }
    }
}
