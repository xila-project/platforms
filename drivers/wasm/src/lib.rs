#![cfg(target_arch = "wasm32")]
#![no_std]

extern crate alloc;

pub mod devices;
pub mod executor;
pub mod log;
pub mod memory;

pub extern crate memory as memory_exported;

// The library tests need the browser interfaces, which Node.js does not have.
#[cfg(test)]
wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);
