//! The calculation of the WPA2 key from the password.
//!
//! The radio library calculates the key in one call, in the Wi-Fi thread. This
//! thread has a higher priority than the main thread, which runs all Xila
//! tasks. The software of the library takes 0.59 s on an ESP32-S3 at 240 MHz,
//! and all tasks and the screen stopped for this time at each start.
//!
//! The function `pbkdf2_sha1` of this module replaces the one of the library:
//! the linker takes an object of a library only for a name that is not defined
//! yet, and this object contains no other function. The SHA accelerator
//! calculates the key. The ESP32 keeps the software: its accelerator cannot
//! continue from a given state.

use core::{
    ffi::{CStr, c_char, c_int, c_uchar, c_uint},
    slice,
};

use esp_hal::{peripherals::SHA, sha::Sha};

mod logic;

/// SHA-1 in the mode register.
const MODE_SHA1: u8 = 0;

/// One SHA-1 block. The digest driver of esp-hal copies its complete context
/// for each block, which makes the calculation of a key much longer.
fn compress(state: &logic::State, block: &logic::Block) -> logic::State {
    let registers = SHA::regs();
    for (register, word) in registers.h_mem_iter().zip(state) {
        // SAFETY: each value is valid.
        register.write(|writer| unsafe { writer.bits(*word) });
    }
    for (register, word) in registers.m_mem_iter().zip(block) {
        // SAFETY: each value is valid.
        register.write(|writer| unsafe { writer.bits(*word) });
    }
    registers
        .continue_()
        .write(|writer| writer.continue_().set_bit());
    while registers.busy().read().state().bit_is_set() {}
    core::array::from_fn(|index| registers.h_mem(index).read().bits())
}

/// # Safety
///
/// As for `pbkdf2_sha1` of the radio library, which has the only caller.
#[unsafe(no_mangle)]
unsafe extern "C" fn pbkdf2_sha1(
    password: *const c_char,
    name: *const c_char,
    name_length: c_uint,
    iterations: c_int,
    key: *mut c_uchar,
    key_length: c_uint,
) -> c_int {
    // SAFETY: the caller provides valid pointers and lengths.
    let (password_bytes, name_bytes) = unsafe {
        (
            CStr::from_ptr(password).to_bytes(),
            slice::from_raw_parts(name.cast(), name_length as usize),
        )
    };
    // A WPA2 password and a network name are always shorter.
    if password_bytes.len() > logic::BLOCK_SIZE || name_bytes.len() > logic::MAXIMUM_NAME_SIZE {
        return -1;
    }
    // SAFETY: the caller provides a valid pointer and length.
    let key = unsafe { slice::from_raw_parts_mut(key, key_length as usize) };

    // SAFETY: no other code of the firmware uses the accelerator, and only the
    // Wi-Fi thread calls this function. The driver supplies the clock.
    let _accelerator = Sha::new(unsafe { SHA::steal() });
    // SAFETY: the mode is valid.
    SHA::regs()
        .mode()
        .write(|writer| unsafe { writer.mode().bits(MODE_SHA1) });
    let iterations = iterations.max(1) as u32;
    logic::derive(password_bytes, name_bytes, iterations, key, compress);
    0
}
