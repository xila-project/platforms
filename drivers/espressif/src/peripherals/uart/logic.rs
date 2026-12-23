//! The drain and configure decisions of the UART node adapter. They use no
//! hardware, so that the host tests them.

use core::task::{Context, Poll, Waker};
use peripherals::uart::{Config, Error};

/// What the decisions need to know from the transmitter.
pub trait Transmitter {
    /// Whether the FIFO is empty and the shift register sent its last frame.
    fn is_idle(&self) -> bool;

    /// Whether the FIFO holds bytes.
    fn has_queued_bytes(&self) -> bool;

    /// Registers `waker` and arms the interrupt for the moment the FIFO
    /// empties. Arming clears the old event.
    fn wake_when_empty(&self, waker: &Waker);
}

/// Waits until the transmitter is idle.
pub fn poll_drain(transmitter: &impl Transmitter, context: &mut Context<'_>) -> Poll<()> {
    if transmitter.is_idle() {
        return Poll::Ready(());
    }
    if transmitter.has_queued_bytes() {
        // The next event comes from the bytes that are queued now.
        transmitter.wake_when_empty(context.waker());
        if transmitter.is_idle() {
            return Poll::Ready(());
        }
        if transmitter.has_queued_bytes() {
            return Poll::Pending;
        }
    }
    // The FIFO is empty and the last frame is still in the shift register. On
    // the ESP32, TX_DONE can precede the end of that frame and no later event
    // reports it. Poll again at once. This lasts at most one frame.
    context.waker().wake_by_ref();
    Poll::Pending
}

/// Whether the adapter must apply `requested`. Applying a configuration resets
/// the FIFOs, so it is refused while the transmitter has unsent bytes.
pub fn needs_apply(
    current: &Config,
    requested: &Config,
    transmitter: &impl Transmitter,
) -> Result<bool, Error> {
    if requested == current {
        return Ok(false);
    }
    if !transmitter.is_idle() {
        return Err(Error::WouldBlock);
    }
    Ok(true)
}
