#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]

extern crate alloc;

mod devices;

// The linker of Windows requires this symbol also for functions that no test calls.
#[cfg(all(test, windows))]
drivers_std::memory::instantiate_global_allocator!();

pub use devices::*;
