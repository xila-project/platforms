//! Atomic operations for the ESP32 and the ESP32-S3, whose compare-and-set
//! instruction is not supported on external PSRAM.
//!
//! The Xtensa `S32C1I` instruction is the only atomic read-modify-write that
//! these chips have. Espressif does not support it on PSRAM: ESP-IDF's
//! sources state that it "does not work in external RAM" and send those
//! addresses through a lock instead, without giving the hardware reason, and
//! the report that led to that fix describes race conditions, with no
//! exception. On the classic WT32-SC01, one uncontended instruction on PSRAM
//! compares and stores correctly (the board's `hardware-atomics-probe`
//! feature), so what is not assured is that its read and its write are
//! atomic, which no test on one core can show. A reference count, lock or
//! flag in PSRAM could then be corrupted silently, so PSRAM cannot back the
//! global heap while the compiler emits that instruction inline.
//!
//! The firmware therefore does what ESP-IDF does when it enables PSRAM
//! (`CONFIG_STDATOMIC_S32C1I_SPIRAM_WORKAROUND`, GCC's
//! `-mdisable-hardware-atomics`):
//!
//! - The build disables the `s32c1i` target feature, so the compiler calls
//!   `__atomic_*` functions for every atomic operation in every crate,
//!   `core` and `alloc` included. The `xtensa-esp32-none-elf` target carries
//!   the flag in `.cargo/config.toml`. On the ESP32-S3, the boards that add
//!   PSRAM to the heap pass it in the board build
//!   (`tools/dev/build_espressif_image.sh`), because their precompiled
//!   Wi-Fi library needs the interrupt context to preserve SCOMPARE1, as
//!   below.
//! - This module provides those functions. They look at the address: internal
//!   memory takes the hardware instruction, as before; PSRAM takes a plain
//!   read and write inside a critical section, which masks interrupts and
//!   holds esp-hal's lock against the other core.
//!
//! [`xila_esp32_hardware_compare_and_set`] is the only Xila function that uses
//! `S32C1I`. `tools/dev/build_espressif_image.sh` checks the ELF file for
//! unexpected uses. The precompiled Wi-Fi library uses the instruction only
//! on internal memory. Its exception handlers must preserve SCOMPARE1 (#208).
//!
//! The function masks interrupts while it sets SCOMPARE1 and runs the
//! instruction. This also protects builds whose exception handlers do not
//! preserve SCOMPARE1.
//!
//! Loads need no protection: an aligned load of at most 32 bits is atomic.
//! Stores to PSRAM take the critical section too, so that a store cannot be
//! lost in the middle of an emulated read-modify-write.
//!
//! The functions are in RAM, as ESP-IDF's are: interrupt handlers and flash
//! routines that run from RAM use atomic operations, and must not depend on
//! code in flash. esp-hal also calls them from its `.rwtext.checked` section,
//! the code that runs while the flash cache is off. Its linker script rejects
//! a reference from that section to flash or to `.rwtext`, so the functions
//! are in `.rwtext.checked` too. Only the PSRAM path takes the critical
//! section, which is in flash. PSRAM is behind the same cache, so that path
//! runs only while flash is readable. It reaches the critical section through
//! [`EXTERNAL_LOCK`].

mod word;

use core::arch::asm;

pub use word::{ESP32_EXTERNAL_RAM, ESP32_S3_EXTERNAL_RAM, EXTERNAL_RAM, is_external};
use word::{Field, Operation};

/// Stores `new` in the word at `pointer` if it holds `expected`, with the
/// `S32C1I` instruction, and returns what the word held.
///
/// # Safety
///
/// `pointer` must be valid for reads and writes, aligned to 4 bytes and in
/// internal memory: the instruction is not supported on PSRAM.
#[esp_hal::ram(unstable(checked))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn xila_esp32_hardware_compare_and_set(
    pointer: *mut u32,
    expected: u32,
    new: u32,
) -> u32 {
    let mut value = new;
    // The assembler refuses the last two instructions while the `s32c1i`
    // feature is disabled, so they are given as bytes, with fixed registers:
    //
    //     wsr.scompare1 a3
    //     s32c1i a4, a2, 0
    //
    // Interrupts are masked around the two instructions. This protects the
    // comparison on builds whose exception handlers do not preserve SCOMPARE1.
    //
    // SAFETY: the caller provides a valid word in internal memory. The
    // interrupt level is restored to what it was.
    unsafe {
        asm!(
            "rsil {state}, 15",
            ".byte 0x30, 0x0c, 0x13",
            ".byte 0x42, 0xe2, 0x00",
            "wsr.ps {state}",
            "rsync",
            state = out(reg) _,
            in("a2") pointer,
            in("a3") expected,
            inout("a4") value,
            options(nostack),
        );
    }
    value
}

/// A value of an atomic type: 1, 2 or 4 bytes.
trait Value: Copy {
    fn to_word(self) -> u32;
    fn from_word(value: u32) -> Self;
}

macro_rules! implement_value {
    ($($type:ty),*) => {$(
        impl Value for $type {
            #[inline(always)]
            fn to_word(self) -> u32 {
                self as u32
            }

            #[inline(always)]
            fn from_word(value: u32) -> Self {
                value as $type
            }
        }
    )*};
}

implement_value!(u8, u16, u32);

/// The functions that enter and leave the critical section.
type Lock = (
    unsafe fn() -> critical_section::RestoreState,
    unsafe fn(critical_section::RestoreState),
);

/// The critical section of the PSRAM path, as pointers in RAM: a direct call
/// would be a reference from `.rwtext.checked` to flash.
#[esp_hal::ram]
static EXTERNAL_LOCK: Lock = (critical_section::acquire, critical_section::release);

/// Runs `access` with interrupts masked and the other core locked out.
/// `access` must not panic.
#[inline(always)]
fn with_external_lock<R>(access: impl FnOnce() -> R) -> R {
    // SAFETY: the static is initialized. The volatile read keeps the compiler
    // from replacing the pointers by direct calls.
    let (acquire, release) = unsafe { (&raw const EXTERNAL_LOCK).read_volatile() };
    // SAFETY: the state goes back to `release` in the same function.
    let state = unsafe { acquire() };
    let result = access();
    // SAFETY: `state` is the result of the matching `acquire`.
    unsafe { release(state) };
    result
}

/// Reads the word of `field` and updates it with the hardware instruction.
///
/// # Safety
///
/// The word must be valid for reads and writes and in internal memory.
#[inline(always)]
unsafe fn update_internal(field: Field, update: impl Fn(u32) -> u32) -> u32 {
    let pointer = field.word as *mut u32;
    word::update(
        field,
        // SAFETY: the caller provides a valid word.
        || unsafe { pointer.read_volatile() },
        // SAFETY: the word is valid, aligned and in internal memory.
        |expected, new| unsafe { xila_esp32_hardware_compare_and_set(pointer, expected, new) },
        update,
    )
}

/// Replaces the value at `pointer` by `update(old)` and returns the old value.
///
/// # Safety
///
/// `pointer` must be valid for reads and writes and aligned.
#[inline(always)]
unsafe fn update<T: Value>(pointer: *mut T, update: impl Fn(u32) -> u32) -> u32 {
    if is_external(pointer as usize) {
        with_external_lock(|| {
            // SAFETY: the caller provides a valid, aligned value. Interrupts
            // are masked and the other core is locked out.
            let old = unsafe { pointer.read_volatile() }.to_word();
            // SAFETY: as above.
            unsafe { pointer.write_volatile(T::from_word(update(old))) };
            old
        })
    } else {
        // SAFETY: the value is valid and in internal memory, and so is the
        // aligned word that holds it.
        unsafe { update_internal(Field::locate(pointer as usize, size_of::<T>()), update) }
    }
}

/// Stores `value` at `pointer`.
///
/// # Safety
///
/// `pointer` must be valid for writes and aligned.
#[inline(always)]
unsafe fn store<T: Value>(pointer: *mut T, value: u32) {
    if is_external(pointer as usize) {
        // SAFETY: the caller provides a valid, aligned value.
        with_external_lock(|| unsafe { pointer.write_volatile(T::from_word(value)) });
    } else {
        // SAFETY: as above; a store to internal memory is atomic.
        unsafe { pointer.write_volatile(T::from_word(value)) };
    }
}

/// Stores `new` at `pointer` if it holds `expected`, and returns the value it
/// held.
///
/// # Safety
///
/// `pointer` must be valid for reads and writes and aligned.
#[inline(always)]
unsafe fn compare_exchange<T: Value>(pointer: *mut T, expected: u32, new: u32) -> u32 {
    if is_external(pointer as usize) {
        with_external_lock(|| {
            // SAFETY: the caller provides a valid, aligned value. Interrupts
            // are masked and the other core is locked out.
            let old = unsafe { pointer.read_volatile() }.to_word();
            if old == T::from_word(expected).to_word() {
                // SAFETY: as above.
                unsafe { pointer.write_volatile(T::from_word(new)) };
            }
            old
        })
    } else {
        let field = Field::locate(pointer as usize, size_of::<T>());
        let word = field.word as *mut u32;
        word::compare_exchange(
            field,
            // SAFETY: the value is valid, and so is the word that holds it.
            || unsafe { word.read_volatile() },
            // SAFETY: the word is valid, aligned and in internal memory.
            |expected, new| unsafe { xila_esp32_hardware_compare_and_set(word, expected, new) },
            expected,
            new,
        )
    }
}

/// The functions that the compiler calls for the atomic operations of one
/// size. The memory orderings are ignored: every operation is sequentially
/// consistent. Values travel as 32-bit words, because the callers do not
/// extend smaller arguments.
macro_rules! atomic_functions {
    (
        $type:ty,
        $load:ident,
        $store:ident,
        $exchange:ident,
        $compare_exchange:ident,
        $(($fetch:ident, $operation:ident)),*
    ) => {
        /// # Safety
        ///
        /// `pointer` must be valid for reads and aligned.
        #[esp_hal::ram(unstable(checked))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $load(pointer: *const $type, _order: i32) -> u32 {
            // SAFETY: the caller provides a valid, aligned value.
            unsafe { pointer.read_volatile() }.to_word()
        }

        /// # Safety
        ///
        /// `pointer` must be valid for writes and aligned.
        #[esp_hal::ram(unstable(checked))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $store(pointer: *mut $type, value: u32, _order: i32) {
            // SAFETY: the caller provides a valid, aligned value.
            unsafe { store(pointer, value) }
        }

        /// # Safety
        ///
        /// `pointer` must be valid for reads and writes and aligned.
        #[esp_hal::ram(unstable(checked))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $exchange(pointer: *mut $type, value: u32, _order: i32) -> u32 {
            // SAFETY: the caller provides a valid, aligned value.
            unsafe { update(pointer, |old| Operation::Exchange.apply(old, value)) }
        }

        /// # Safety
        ///
        /// `pointer` and `expected` must be valid for reads and writes and
        /// aligned.
        #[esp_hal::ram(unstable(checked))]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $compare_exchange(
            pointer: *mut $type,
            expected: *mut $type,
            desired: u32,
            _success: i32,
            _failure: i32,
        ) -> bool {
            // SAFETY: the caller provides a valid expected value.
            let wanted = unsafe { expected.read() };
            // SAFETY: the caller provides a valid, aligned value.
            let old = <$type>::from_word(unsafe {
                compare_exchange(pointer, wanted.to_word(), desired)
            });
            if old == wanted {
                true
            } else {
                // SAFETY: the caller provides a valid expected value.
                unsafe { expected.write(old) };
                false
            }
        }

        $(
            /// # Safety
            ///
            /// `pointer` must be valid for reads and writes and aligned.
            #[esp_hal::ram(unstable(checked))]
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn $fetch(pointer: *mut $type, value: u32, _order: i32) -> u32 {
                // SAFETY: the caller provides a valid, aligned value.
                unsafe { update(pointer, |old| Operation::$operation.apply(old, value)) }
            }
        )*
    };
}

atomic_functions!(
    u8,
    __atomic_load_1,
    __atomic_store_1,
    __atomic_exchange_1,
    __atomic_compare_exchange_1,
    (__atomic_fetch_add_1, Add),
    (__atomic_fetch_sub_1, Subtract),
    (__atomic_fetch_and_1, And),
    (__atomic_fetch_or_1, Or),
    (__atomic_fetch_xor_1, Xor),
    (__atomic_fetch_nand_1, Nand)
);
atomic_functions!(
    u16,
    __atomic_load_2,
    __atomic_store_2,
    __atomic_exchange_2,
    __atomic_compare_exchange_2,
    (__atomic_fetch_add_2, Add),
    (__atomic_fetch_sub_2, Subtract),
    (__atomic_fetch_and_2, And),
    (__atomic_fetch_or_2, Or),
    (__atomic_fetch_xor_2, Xor),
    (__atomic_fetch_nand_2, Nand)
);
atomic_functions!(
    u32,
    __atomic_load_4,
    __atomic_store_4,
    __atomic_exchange_4,
    __atomic_compare_exchange_4,
    (__atomic_fetch_add_4, Add),
    (__atomic_fetch_sub_4, Subtract),
    (__atomic_fetch_and_4, And),
    (__atomic_fetch_or_4, Or),
    (__atomic_fetch_xor_4, Xor),
    (__atomic_fetch_nand_4, Nand)
);
