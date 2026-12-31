//! The Espressif firmware shared by every board.
//!
//! A board crate initializes its chip, makes a [`Chip`] and declares its
//! [`system::System`] from the parts of this crate, then calls [`start`]. The crate
//! `xila-system` documents the order of the start. A board can also give a [`Board`]
//! to [`run`], which makes the declaration.
//!
//! The board crate selects the chip: it enables exactly one chip feature of
//! esp-hal, `xila-drivers-espressif` and the bootloader crate.
//! It also provides the panic handler and the application descriptor.
#![no_std]
#![cfg(all(
    target_os = "none",
    any(target_arch = "xtensa", target_arch = "riscv32")
))]

extern crate alloc;

#[cfg(feature = "display")]
pub mod backlight;
mod board;
mod chip;
#[cfg(feature = "crash")]
pub mod crash;
mod flash;
#[cfg(feature = "display")]
pub mod graphics;
#[cfg(feature = "i2s-board-test")]
mod i2s_board_test;
#[cfg(feature = "native-dev")]
pub mod native;
#[cfg(feature = "display")]
pub mod panel;
pub mod panic;
mod parts;
// This test exercises the compiler atomics used by PSRAM-capable boards.
#[cfg(target_has_atomic = "ptr")]
pub mod psram_self_test;
mod sd_card;
pub mod session;

#[cfg(feature = "power-management")]
mod power_configuration;

use alloc::boxed::Box;
use core::{mem::MaybeUninit, ptr::addr_of_mut};

use drivers_espressif::{console, memory::MemoryManager, real_time_clock::InternalRealTimeClock};
use xila::{task, time};

#[cfg(feature = "display")]
pub use board::AsynchronousFlush;
#[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
pub use board::WasmRunner;
pub use board::{
    Board, Display, ExternalMemory, MemoryReport, StoragePartition, parse_decimal, run,
};
#[cfg(feature = "wifi")]
pub use board::{run_with_station, run_with_wifi};
pub use chip::{Chip, start};
pub use drivers_espressif;
/// The board installs its ring with [`install_log_ring`].
#[cfg(feature = "log-ring")]
pub use drivers_shared::log_ring;
pub use parts::*;
pub use sd_card::{OpenedSdCard, sd_card};
pub use system;
#[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
pub use wasm;

/// The static internal heap reservation.
#[cfg(not(feature = "wifi"))]
pub const HEAP_SIZE: usize = 256 * 1024;
// The radio and scheduler add internal code and data. Leave room for the
// executor's main stack in the shared instruction/data SRAM bank.
#[cfg(feature = "wifi")]
pub const HEAP_SIZE: usize = 212 * 1024;
static mut HEAP: [MaybeUninit<u8>; HEAP_SIZE] = [MaybeUninit::uninit(); HEAP_SIZE];

// The size of the reclaimed region comes from esp-bootloader-esp-idf, which
// defines it in the linker scripts. On the ESP32-S3 and the ESP32-P4 it leaves
// out the top 8 KiB, the stack that the ROM gives the second CPU (esp-hal#6986).
const RECLAIMED_HEAP_SIZE: usize = {
    let size = esp_bootloader_esp_idf::RECLAIMED_MEMORY_SIZE;
    #[cfg(feature = "native-dev")]
    let size = {
        assert!(size >= native::ARENA_SIZE);
        size - native::ARENA_SIZE
    };
    size
};

// The linker places this buffer and the native executable arena in separate
// ranges within the same section. It rejects a reservation that exceeds DRAM2.
#[esp_hal::ram(reclaimed)]
static mut RECLAIMED_HEAP: [MaybeUninit<u8>; RECLAIMED_HEAP_SIZE] =
    [MaybeUninit::uninit(); RECLAIMED_HEAP_SIZE];

/// When the firmware was built, in seconds since the Unix epoch. The minimum
/// timestamp a real-time clock reading must reach to seed UTC, and the fallback
/// epoch itself when no clock is available. It is also the floor of
/// [`internal_real_time_clock`].
const BUILD_EPOCH: i64 = include!(concat!(env!("OUT_DIR"), "/build_epoch"));

/// The build date as a UTC timestamp: the initial clock value at boot, the
/// floor for real-time clock readings that may seed UTC, and the floor for
/// answers from the network.
fn build_date() -> time::Timestamp {
    time::Timestamp::from_seconds(BUILD_EPOCH)
}

/// Set up the internal real-time clock of the chip for [`Board::real_time_clock`].
/// It rejects a time before the build date. Call it after [`initialize_heap`].
#[inline]
pub fn internal_real_time_clock(
    timer: esp_hal::peripherals::RTC_TIMER<'static>,
) -> &'static InternalRealTimeClock {
    Box::leak(Box::new(InternalRealTimeClock::new(
        esp_hal::rtc_cntl::Rtc::new(timer),
        BUILD_EPOCH,
    )))
}

/// Keep the recent log lines in a static buffer of `$capacity` bytes, a power of
/// two. The board calls it one time, before [`start`]. Without the `log-ring`
/// feature, it adds nothing.
///
/// This is a macro because the size of a static cannot come from a parameter.
#[cfg(feature = "log-ring")]
#[macro_export]
macro_rules! install_log_ring {
    ($capacity:literal) => {{
        static LOG_RING: $crate::log_ring::RingBuffer<$capacity> =
            $crate::log_ring::RingBuffer::new();
        $crate::log_ring::install(&LOG_RING);
    }};
}

/// Without the `log-ring` feature, this adds nothing.
#[cfg(not(feature = "log-ring"))]
#[macro_export]
macro_rules! install_log_ring {
    ($capacity:literal) => {};
}

/// The command-line shell, which every board mounts.
pub const SHELL_PATH: &str = "/system/executables/command_line_shell";

/// The graphical shell, mounted when the firmware has the `graphical-shell` feature.
pub const GRAPHICAL_SHELL_PATH: &str = "/system/executables/graphical_shell";

static TASK_MANAGER: task::Manager = task::Manager::new();

#[cfg(not(feature = "wifi"))]
drivers_espressif::instantiate_global_allocator!();
// Prefer PSRAM for ordinary allocations when present to reserve internal
// memory for the radio and other allocations with hardware constraints.
#[cfg(feature = "wifi")]
static __DRIVERS_ESPRESSIF_MEMORY_ALLOCATOR: MemoryManager =
    MemoryManager::with_large_allocation_threshold(Some(0));
#[cfg(feature = "wifi")]
drivers_espressif::instantiate_global_allocator!(&__DRIVERS_ESPRESSIF_MEMORY_ALLOCATOR);

/// Registers the static and reclaimed internal heap reservations. Returns the
/// allocator so the board can add PSRAM. Call once after the bootloader handoff.
pub fn initialize_heap() -> &'static MemoryManager {
    console::paint_main_stack();
    let heap = heap();
    // SAFETY: the reservation is static SRAM that only the allocator uses;
    // `init_internal` fails when called a second time.
    assert!(
        unsafe { heap.init_internal(addr_of_mut!(HEAP).cast(), HEAP_SIZE) },
        "The heap was already initialized"
    );
    initialize_reclaimed_heap(heap);
    heap
}

/// Uses a board-provided internal SRAM reservation in place of the default.
///
/// # Safety
///
/// The reservation must be in DMA-capable internal data SRAM that remains
/// accessible during flash operations. Call once after the bootloader handoff.
pub unsafe fn initialize_heap_from_slice(
    reservation: &'static mut [MaybeUninit<u8>],
) -> &'static MemoryManager {
    console::paint_main_stack();
    let heap = heap();
    assert!(
        unsafe { heap.init_internal_from_slice(reservation) },
        "Could not initialize the internal heap"
    );
    initialize_reclaimed_heap(heap);
    heap
}

fn initialize_reclaimed_heap(heap: &MemoryManager) {
    if RECLAIMED_HEAP_SIZE != 0 {
        // SAFETY: The linker reserves this exclusive range in reclaimed SRAM.
        // Each caller initializes the main region first, which rejects a second call.
        // So this is the only reference to the static.
        let region = unsafe { (&raw mut RECLAIMED_HEAP).as_mut_unchecked() };
        assert!(
            unsafe { heap.init_reclaimed_internal(region) },
            "Could not register reclaimed internal SRAM"
        );
    }
}

/// The allocator behind the global heap.
pub fn heap() -> &'static MemoryManager {
    &__DRIVERS_ESPRESSIF_MEMORY_ALLOCATOR
}

#[cfg(feature = "stackful")]
unsafe fn allocate_stack(layout: core::alloc::Layout) -> *mut u8 {
    use xila::memory::ManagerTrait as _;

    // SAFETY: `heap()` is initialized before `start()`. Requesting
    // `CapabilityFlags::AlwaysAccessible` guarantees internal SRAM (never
    // PSRAM), keeping coroutine stacks valid and accessible across flash
    // operations and interrupts.
    unsafe { heap().allocate(xila::memory::CapabilityFlags::AlwaysAccessible, layout) }
        .map_or(core::ptr::null_mut(), core::ptr::NonNull::as_ptr)
}

#[cfg(feature = "stackful")]
unsafe fn deallocate_stack(ptr: *mut u8, layout: core::alloc::Layout) {
    use xila::memory::ManagerTrait as _;

    if let Some(ptr) = core::ptr::NonNull::new(ptr) {
        // SAFETY: `ptr` was allocated by `allocate_stack` from `heap()` with
        // the exact matching `layout`.
        unsafe { heap().deallocate(ptr, layout) };
    }
}

/// The random bytes of the cryptographic libraries (`getrandom_backend` in
/// `.cargo/config.toml`), from the function that fills the random device. It
/// gives an error before the board makes that device.
#[cfg(feature = "secure-shell-server")]
#[unsafe(no_mangle)]
unsafe extern "Rust" fn __getrandom_v03_custom(
    destination: *mut u8,
    length: usize,
) -> Result<(), getrandom::Error> {
    // SAFETY: the caller gives a buffer of `length` bytes that it can write.
    let buffer = unsafe {
        destination.write_bytes(0, length);
        core::slice::from_raw_parts_mut(destination, length)
    };
    drivers_espressif::random::hardware::fill(buffer).map_err(|_| getrandom::Error::UNEXPECTED)
}
