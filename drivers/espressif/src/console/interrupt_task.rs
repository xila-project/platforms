//! Runs one future in the interrupt handlers that wake it.
//!
//! The UART console receives with this module. A task of the cooperative
//! executor can wait tens of milliseconds for the other tasks. The 128-byte
//! receive FIFO fills in 11 ms at 115200 baud, and the UART has no flow
//! control. The handler of the UART wakes the receive future, and the waker
//! polls the future before the handler returns. The bytes then go to the input
//! queue, which holds 256 bytes (xila-project/platforms#590).

use alloc::boxed::Box;
use core::{
    cell::RefCell,
    convert::Infallible,
    future::Future,
    pin::Pin,
    ptr,
    task::{Context, RawWaker, RawWakerVTable, Waker},
};

use critical_section::Mutex;

struct Slot(Option<Pin<Box<dyn Future<Output = Infallible>>>>);

// SAFETY: the future of an asynchronous esp-hal driver is not `Send` because its
// interrupt handler is bound to one core. The caller of `start` runs on that
// core, and only that handler wakes the future, so no other core uses it.
unsafe impl Send for Slot {}

static SLOT: Mutex<RefCell<Slot>> = Mutex::new(RefCell::new(Slot(None)));

static VTABLE: RawWakerVTable =
    RawWakerVTable::new(|_| raw_waker(), |_| poll(), |_| poll(), |_| {});

fn raw_waker() -> RawWaker {
    RawWaker::new(ptr::null(), &VTABLE)
}

fn poll() {
    critical_section::with(|section| {
        // The slot is already borrowed only if the future wakes itself while it
        // runs. The future that runs the console input does not do this.
        if let Ok(mut slot) = SLOT.borrow(section).try_borrow_mut()
            && let Some(future) = slot.0.as_mut()
        {
            // SAFETY: the functions of the table ignore the data pointer and are
            // safe to call from any context.
            let waker = unsafe { Waker::from_raw(raw_waker()) };
            // The output type has no value, so the future stays pending.
            let _ = future.as_mut().poll(&mut Context::from_waker(&waker));
        }
    });
}

/// Polls `future` once, then each time that something wakes it. Call once, on
/// the core that handles the interrupts that wake the future. The future must
/// only do work that is short and safe in an interrupt handler.
pub(super) fn start(future: impl Future<Output = Infallible> + 'static) {
    let future = Box::pin(future);
    critical_section::with(|section| SLOT.borrow(section).borrow_mut().0 = Some(future));
    poll();
}
