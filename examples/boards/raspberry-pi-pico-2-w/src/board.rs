//! What is specific to the Raspberry Pi Pico 2 W: the memory layout, the
//! crash handling and the way back to the USB boot mode of the RP2350.

#[cfg(feature = "crash-report")]
use core::{
    fmt::{self, Write},
    mem::MaybeUninit,
};

use drivers_raspberry_pi::reset;

/// The watchdog scratch register that counts the crashes in a row.
const CRASH_COUNT_REGISTER: usize = 0;

/// Crashes in a row after which the board enters its USB boot mode instead of
/// starting a firmware that cannot stay up.
const CRASH_LIMIT: u32 = 3;

#[cfg(feature = "crash-report")]
const CRASH_MAGIC: u32 = 0x5843_5248;
#[cfg(feature = "crash-report")]
const CRASH_MESSAGE_SIZE: usize = 248;

/// The hook of the "1200 bps touch": the USB boot mode of the boot ROM.
#[cfg(not(feature = "uart-console"))]
pub fn enter_bootloader() {
    reset::enter_bootloader()
}

/// The unique identifier of the chip, from its OTP memory: the serial number
/// of the USB port.
#[cfg(not(feature = "uart-console"))]
pub fn device_identifier() -> u64 {
    embassy_rp::otp::get_chipid().unwrap_or(0)
}

/// The RAM between the static data and the stack.
pub fn heap_region() -> (*mut u8, usize) {
    unsafe extern "C" {
        static mut __sheap: u8;
        static _heap_end: u8;
    }
    let start = &raw mut __sheap;
    (start, (&raw const _heap_end) as usize - start as usize)
}

/// The part of the flash that holds the root file system: its XIP address
/// and its size.
#[expect(
    dead_code,
    reason = "nanoflash generates constants for every region; the firmware reads the storage region"
)]
mod layout {
    include!(concat!(env!("OUT_DIR"), "/nanoflash_layout.rs"));
}

/// The size of the flash chip.
pub const FLASH_SIZE: usize = 4 * 1024 * 1024;

pub fn storage_region() -> (usize, usize) {
    (
        layout::storage::ADDRESS as usize,
        layout::storage::SIZE as usize,
    )
}

#[cfg(feature = "crash-report")]
#[repr(C)]
struct CrashRecord {
    magic: u32,
    length: u32,
    message: [u8; CRASH_MESSAGE_SIZE],
}

/// At the end of the RAM, after the stack. A watchdog reset keeps the RAM.
#[cfg(feature = "crash-report")]
#[unsafe(link_section = ".crash_record")]
static mut CRASH_RECORD: MaybeUninit<CrashRecord> = MaybeUninit::uninit();

#[cfg(feature = "crash-report")]
struct Message {
    bytes: [u8; CRASH_MESSAGE_SIZE],
    length: usize,
}

#[cfg(feature = "crash-report")]
impl Write for Message {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let count = text.len().min(self.bytes.len() - self.length);
        self.bytes[self.length..self.length + count].copy_from_slice(&text.as_bytes()[..count]);
        self.length += count;
        Ok(())
    }
}

/// Saves the crash message for the next start.
#[cfg(feature = "crash-report")]
fn save_crash_message(arguments: fmt::Arguments) {
    let mut message = Message {
        bytes: [0; CRASH_MESSAGE_SIZE],
        length: 0,
    };
    let _ = message.write_fmt(arguments);
    // SAFETY: interrupts are off and nothing else runs: the record is ours.
    unsafe {
        (&raw mut CRASH_RECORD)
            .cast::<CrashRecord>()
            .write_volatile(CrashRecord {
                magic: CRASH_MAGIC,
                length: message.length as u32,
                message: message.bytes,
            });
    }
}

/// Ends the run after a panic, a fault or an unexpected interrupt.
///
/// The stack that is in use can be almost full. A fault while the message is
/// formatted would replace the message, so this function removes the stack limit.
/// Its own frame must stay small: the limit still applies when it starts.
fn crash(#[cfg(feature = "crash-report")] arguments: fmt::Arguments) -> ! {
    cortex_m::interrupt::disable();
    // SAFETY: a limit of zero permits all addresses, and the board resets soon.
    unsafe { cortex_m::register::msplim::write(0) };
    cortex_m::asm::isb();
    restart(
        #[cfg(feature = "crash-report")]
        arguments,
    )
}

/// Restarts the board, or enters the USB boot mode after [`CRASH_LIMIT`]
/// consecutive crashes.
#[inline(never)]
fn restart(#[cfg(feature = "crash-report")] arguments: fmt::Arguments) -> ! {
    #[cfg(feature = "crash-report")]
    save_crash_message(arguments);
    let count = reset::scratch(CRASH_COUNT_REGISTER).saturating_add(1);
    if count >= CRASH_LIMIT {
        reset::set_scratch(CRASH_COUNT_REGISTER, 0);
        reset::enter_bootloader()
    }
    reset::set_scratch(CRASH_COUNT_REGISTER, count);
    reset::restart()
}

/// The message the previous run left when it crashed, once.
#[cfg(feature = "crash-report")]
pub fn take_crash_message(buffer: &mut [u8; CRASH_MESSAGE_SIZE]) -> Option<&str> {
    let record = (&raw mut CRASH_RECORD).cast::<CrashRecord>();
    // SAFETY: the record is plain bytes, valid whatever the RAM holds, and only
    // the start, before any interrupt can crash, reads it.
    let length = unsafe {
        if (&raw const (*record).magic).read_volatile() != CRASH_MAGIC {
            return None;
        }
        (&raw mut (*record).magic).write_volatile(0);
        *buffer = (&raw const (*record).message).read_volatile();
        ((&raw const (*record).length).read_volatile() as usize).min(CRASH_MESSAGE_SIZE)
    };
    Some(match core::str::from_utf8(&buffer[..length]) {
        Ok(message) => message,
        // Cut in the middle of a character: keep what is whole.
        Err(error) => core::str::from_utf8(&buffer[..error.valid_up_to()]).unwrap_or(""),
    })
}

/// Forgets the crashes counted so far: this run stayed up.
pub fn mark_stable() {
    reset::set_scratch(CRASH_COUNT_REGISTER, 0);
}

#[panic_handler]
fn panic(_information: &core::panic::PanicInfo) -> ! {
    crash(
        #[cfg(feature = "crash-report")]
        format_args!("{_information}"),
    )
}

/// The entry of the hard fault handler.
///
/// After a stack overflow, the stack pointer is at the stack limit or a few bytes
/// above it, and a push in the handler would lock up the processor. The handler
/// thus uses the main stack again from its top. It reads the registers to report
/// from the exception frame before that, because the main stack can hold the frame.
#[unsafe(naked)]
#[unsafe(no_mangle)]
unsafe extern "C" fn HardFault() -> ! {
    core::arch::naked_asm!(
        "mrs r0, MSP",
        "ldrd r1, r2, [r0, #20]",
        "ldr r3, =_stack_start",
        "msr MSP, r3",
        "b {}",
        sym report_hard_fault,
    )
}

/// Reports the hard fault with the exception frame at `_frame`, which holds the link
/// register `_caller` and the program counter `_address`.
extern "C" fn report_hard_fault(_frame: u32, _caller: u32, _address: u32) -> ! {
    #[cfg(feature = "crash-report")]
    {
        /// `UFSR.STKOF` in `CFSR`.
        const STACK_OVERFLOW: u32 = 1 << 20;
        // SAFETY: a read of the fault status has no effect.
        let status = unsafe { (*cortex_m::peripheral::SCB::PTR).cfsr.read() };
        let kind = if status & STACK_OVERFLOW == 0 {
            "hard fault"
        } else if _frame == cortex_m::register::msplim::read() {
            // The frame did not fit above the limit, thus the processor did not
            // write it. The memory there holds other data.
            crash(format_args!("stack overflow (frame unavailable)"))
        } else {
            "stack overflow"
        };
        crash(format_args!(
            "{kind} at {_address:#010x} (called from {_caller:#010x})"
        ))
    }
    #[cfg(not(feature = "crash-report"))]
    crash()
}

/// An interrupt nothing handles: a bug.
#[cortex_m_rt::exception]
unsafe fn DefaultHandler(_interrupt: i16) -> ! {
    crash(
        #[cfg(feature = "crash-report")]
        format_args!("unhandled interrupt {_interrupt}"),
    )
}
