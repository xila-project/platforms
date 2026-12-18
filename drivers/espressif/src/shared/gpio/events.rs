//! Edge detection of GPIO input lines with the esp-hal asynchronous waits.
//!
//! One boxed future waits for each watched line. It owns the pin and is armed
//! again in the same allocation after each detection, so a detection allocates
//! nothing. esp-hal latches a finished wait until the next poll, so the first
//! edge between two reads is kept, and the later ones merge into it.

use alloc::boxed::Box;
use core::{
    future::Future,
    task::{Context, Poll, Waker},
};

use esp_hal::gpio::{Event, Flex, interconnect::InputSignal};
use peripherals::gpio::{EdgeInput, Edges, PinState};

use super::{Error, GpioInput, Result, detach};

/// Polls the armed wait. Returns whether an edge was detected.
type Wait = Box<dyn FnMut(&mut Context<'_>) -> bool + Send>;

/// An input pin that returns to high impedance when it is dropped.
struct Pin(Flex<'static>);

impl Drop for Pin {
    fn drop(&mut self) {
        detach(&mut self.0);
    }
}

/// The pin of an input line. The armed wait owns it while the line is watched.
pub(super) struct InputLine {
    /// Reads the level while the wait owns the pin.
    level: InputSignal<'static>,
    pin: Option<Pin>,
    watch: Option<(Edges, Wait)>,
}

impl InputLine {
    pub(super) fn new(pin: Flex<'static>) -> Self {
        Self {
            level: pin.peripheral_input(),
            pin: Some(Pin(pin)),
            watch: None,
        }
    }

    pub(super) fn is_high(&self) -> bool {
        self.level.is_input_high()
    }

    /// Stops the detection and returns the pin to high impedance.
    pub(super) fn detach(&mut self) {
        self.watch = None;
        self.pin = None;
    }
}

async fn wait(mut pin: Pin, event: Event) -> Pin {
    pin.0.wait_for(event).await;
    pin
}

/// Builds the wait for `event` and arms it.
fn watch(pin: Pin, event: Event) -> Wait {
    let mut future = Box::pin(wait(pin, event));
    let mut again = false;
    let mut wait_again = move |context: &mut Context<'_>| {
        let detected = core::mem::take(&mut again);
        let Poll::Ready(pin) = future.as_mut().poll(context) else {
            return detected;
        };
        future.set(wait(pin, event));
        // A fast signal can end the new wait at once. Do not loop: report this
        // edge in the next call, which also arms the pin again.
        if let Poll::Ready(pin) = future.as_mut().poll(context) {
            future.set(wait(pin, event));
            again = true;
        }
        true
    };
    // The first poll arms the pin. No waker is necessary: each `read` and
    // `poll` checks for an edge with its own waker before it waits.
    wait_again(&mut Context::from_waker(Waker::noop()));
    Box::new(wait_again)
}

impl EdgeInput for GpioInput<'_> {
    fn listen(&mut self, edges: Edges) -> Result<()> {
        let pin = self.line.pin.take().ok_or(Error::AlreadyReserved)?;
        let event = match edges {
            Edges::Rising => Event::RisingEdge,
            Edges::Falling => Event::FallingEdge,
            Edges::Both => Event::AnyEdge,
        };
        self.line.watch = Some((edges, watch(pin, event)));
        Ok(())
    }

    fn poll_edge(&mut self, context: &mut Context<'_>) -> Poll<Result<PinState>> {
        let Some((edges, wait)) = self.line.watch.as_mut() else {
            return Poll::Ready(Err(Error::Unsupported));
        };
        if !wait(context) {
            return Poll::Pending;
        }
        let high = match edges {
            Edges::Rising => true,
            Edges::Falling => false,
            // The level after the newest edge.
            Edges::Both => self.line.level.is_input_high(),
        };
        Poll::Ready(Ok(if high { PinState::High } else { PinState::Low }))
    }
}
