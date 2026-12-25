//! The executable formats the example registers besides its static executables.
//!
//! The `native-executables` feature adds the handler for native programs, backed by
//! the host's executable memory. Core starts only the programs of installed packages.
//! With `native-dev`, Core starts each ELF file that the user can execute, so enable
//! it only on a trusted file system. The programs have no sandbox.

use xila::executable::ExecutableFormat;

#[cfg(all(
    feature = "native-executables",
    not(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))
))]
compile_error!("The `native-executables` feature needs Linux on x86-64 or AArch64.");

#[cfg(feature = "native-executables")]
mod native {
    use drivers_std::executable_memory::ExecutableMemory;
    use xila::executable::NativeFormat;

    /// Usable coroutine stack of a native executable.
    const STACK_SIZE: usize = 256 * 1024;
    /// Largest ELF file the handler reads.
    const FILE_LIMIT: usize = 16 * 1024 * 1024;
    /// Largest installed image.
    const IMAGE_LIMIT: usize = 16 * 1024 * 1024;

    static MEMORY: ExecutableMemory = ExecutableMemory::new();

    // SAFETY: native programs are trusted: Core starts only those that root
    // installed, or the files of a developer with `native-dev`. They are built for
    // the current startup ABI. The std executor never moves a task to another thread.
    pub static FORMAT: NativeFormat =
        unsafe { NativeFormat::new(&MEMORY, STACK_SIZE, FILE_LIMIT, IMAGE_LIMIT) };
}

/// The formats to put in the executable context.
#[cfg(feature = "native-executables")]
pub static FORMATS: &[ExecutableFormat] = &[native::FORMAT.registration()];
/// The formats to put in the executable context.
#[cfg(not(feature = "native-executables"))]
pub static FORMATS: &[ExecutableFormat] = &[];
