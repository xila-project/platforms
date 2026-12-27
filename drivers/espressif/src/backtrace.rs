//! Walk the stack of the calling core of an ESP32 or an ESP32-S3.

use core::{arch::asm, ops::Range};

use esp_hal::system::Cpu;

pub struct Registers {
    pub stack_pointer: usize,
    pub link_register: usize,
}

impl Registers {
    /// Capture the current register window, then spill older windows to RAM.
    #[inline(always)]
    pub fn capture() -> Self {
        let stack_pointer;
        let link_register;
        // SAFETY: The rotations visit all windows and return to the initial
        // one. Referencing a12 forces the window overflow handler to spill.
        // See esp-backtrace's Xtensa register-window walk.
        unsafe {
            asm!(
                "mov {stack}, a1",
                "mov {link}, a0",
                "and a12, a12, a12", "rotw 3",
                "and a12, a12, a12", "rotw 3",
                "and a12, a12, a12", "rotw 3",
                "and a12, a12, a12", "rotw 3",
                "and a12, a12, a12", "rotw 4",
                stack = out(reg) stack_pointer,
                link = out(reg) link_register,
            );
        }
        Self {
            stack_pointer,
            link_register: normalize_return_address(link_register),
        }
    }
}

fn normalize_return_address(address: usize) -> usize {
    if address & 0x3fff_ffff == 0 {
        0
    } else {
        (address & 0x3fff_ffff) | 0x4000_0000
    }
}

// esp-hal 1.2.2's linker script defines only the core 0 stack bounds. Define
// the core 1 bounds as weak zeroes: a linker script that provides them with
// strong definitions overrides these, and a zero address then means that the
// symbols were not provided.
core::arch::global_asm!(
    ".weak _stack_start_cpu1",
    ".weak _stack_end_cpu1",
    ".set _stack_start_cpu1, 0",
    ".set _stack_end_cpu1, 0",
);

pub fn main_stack_bounds() -> Range<usize> {
    unsafe extern "C" {
        static _stack_end_cpu0: u8;
        static _stack_start_cpu0: u8;
        static _stack_end_cpu1: u8;
        static _stack_start_cpu1: u8;
    }
    let (end, start) = if Cpu::current() == Cpu::ProCpu {
        (
            (&raw const _stack_end_cpu0).addr(),
            (&raw const _stack_start_cpu0).addr(),
        )
    } else {
        (
            (&raw const _stack_end_cpu1).addr(),
            (&raw const _stack_start_cpu1).addr(),
        )
    };
    // A zero bound means the linker script does not provide this core's stack
    // symbols (esp-hal 1.2.2 provides only the core 0 ones).
    if end == 0 || start == 0 || end >= start {
        return 0..0;
    }
    end..start
}

/// The internal data RAM of the chip, which holds every stack: the stacks of
/// both cores, the Wi-Fi threads and the native programs.
///
/// All of it is readable at any time, so a walk inside it causes no fault, also
/// when a stack is damaged. The register spill before the walk can still fault
/// when a register holds a damaged stack pointer. The range ends before the
/// memory that the ESP32-S3 can use as its data cache.
pub const STACK_MEMORY: Range<usize> = if cfg!(feature = "esp32") {
    0x3ffa_e000..0x4000_0000
} else {
    0x3fc8_8000..0x3fcf_0000
};

/// Read the return address and previous stack pointer from the base save area.
/// A frame must lie in the bounds and its caller must move toward the end.
///
/// # Safety
/// The bounds must cover readable memory.
unsafe fn caller(stack_pointer: usize, bounds: &Range<usize>) -> Option<(usize, usize)> {
    let base = stack_pointer.checked_sub(16)?;
    if base < bounds.start || stack_pointer > bounds.end || !stack_pointer.is_multiple_of(16) {
        return None;
    }

    let address: usize;
    let parent: usize;
    // SAFETY: The aligned pair is inside the established readable stack.
    // Assembly reads the saved words as hardware values, including padding.
    unsafe {
        asm!(
            "l32i {address}, {base}, 0",
            "l32i {parent}, {base}, 4",
            base = in(reg) base,
            address = out(reg) address,
            parent = out(reg) parent,
            options(readonly, nostack),
        );
    }
    let address = normalize_return_address(address);
    if address == 0 || parent <= stack_pointer || parent > bounds.end {
        return None;
    }
    Some((address - 3, parent))
}

/// The addresses of the calls above the frame at `stack_pointer`, inner first.
/// The walk stops at the first frame that is not in `bounds`. Each step moves
/// toward the end of the bounds, so the walk always ends.
///
/// # Safety
/// The bounds must cover readable memory.
/// The frame at `stack_pointer` must stay active while the iterator is in use.
pub unsafe fn calls(mut stack_pointer: usize, bounds: Range<usize>) -> impl Iterator<Item = usize> {
    core::iter::from_fn(move || {
        // SAFETY: The caller established the bounds.
        let (address, parent) = unsafe { caller(stack_pointer, &bounds) }?;
        stack_pointer = parent;
        Some(address)
    })
}
