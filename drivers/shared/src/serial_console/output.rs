//! Output queues for serial console transports.

use core::{cell::RefCell, task::Poll};
use critical_section::Mutex;
use drivers_core::terminal::RingBuffer;
use embassy_sync::waitqueue::WakerRegistration;

mod line;

pub use line::{LineOutput, LogMessage};

/// Serializes access to an output queue, including its wake registrations.
pub struct OutputQueue<State>(Mutex<RefCell<State>>);

impl<State> OutputQueue<State> {
    /// Wraps a queue state for use by a console.
    pub const fn new(state: State) -> Self {
        Self(Mutex::new(RefCell::new(state)))
    }

    /// Accesses the queue and its wake registrations in one critical section.
    #[inline]
    pub fn with<Value>(&self, function: impl FnOnce(&mut State) -> Value) -> Value {
        critical_section::with(|section| function(&mut self.0.borrow(section).borrow_mut()))
    }
}

#[doc(hidden)]
pub struct OutputState<const CAPACITY: usize, Writers, Mode> {
    queue: RingBuffer<CAPACITY>,
    writers: Writers,
    runner: WakerRegistration,
    mode: Mode,
}

impl<const CAPACITY: usize, Writers, Mode> OutputState<CAPACITY, Writers, Mode> {
    const fn new(writers: Writers, mode: Mode) -> Self {
        Self {
            queue: RingBuffer::new(),
            writers,
            runner: WakerRegistration::new(),
            mode,
        }
    }

    /// Whether all queued bytes have been taken by the transport.
    pub const fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    fn register_runner(&mut self, context: &core::task::Context<'_>) {
        self.runner.register(context.waker());
    }
}

#[cfg(any(feature = "usb-console", feature = "uart-console"))]
pub(super) mod packet {
    use core::{fmt, task::Context};

    use super::*;
    use crate::serial_console::logic::{OverwriteOldest, QueueWriter};

    pub(in crate::serial_console) type PacketOutput<const CAPACITY: usize> =
        OutputState<CAPACITY, WakerRegistration, ()>;

    impl<const CAPACITY: usize> PacketOutput<CAPACITY> {
        pub(in crate::serial_console) const fn new_packet() -> Self {
            Self::new(WakerRegistration::new(), ())
        }

        pub(in crate::serial_console) fn take_packet(
            &mut self,
            packet: &mut [u8],
        ) -> (usize, bool) {
            let count = self.queue.pop_slice(packet);
            if count > 0 {
                self.writers.wake();
            }
            (count, count == packet.len() && self.is_empty())
        }

        pub(in crate::serial_console) fn poll_packet(&mut self, context: &Context<'_>) -> Poll<()> {
            if self.is_empty() {
                self.register_runner(context);
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        }

        pub(in crate::serial_console) fn write_to_host(
            &mut self,
            context: &Context<'_>,
            bytes: &[u8],
            connected: bool,
        ) -> Poll<usize> {
            let count = if connected {
                if self.queue.is_full() {
                    self.writers.register(context.waker());
                    return Poll::Pending;
                }
                self.queue.push_slice(bytes)
            } else {
                self.queue.push_slice_overwrite(bytes)
            };
            self.runner.wake();
            Poll::Ready(count)
        }

        pub(in crate::serial_console) fn flush_to_host(
            &mut self,
            context: &Context<'_>,
            connected: bool,
        ) -> Poll<()> {
            if !connected || self.is_empty() {
                Poll::Ready(())
            } else {
                self.writers.register(context.waker());
                Poll::Pending
            }
        }

        pub(in crate::serial_console) fn wake_writers(&mut self) {
            self.writers.wake();
        }

        pub(in crate::serial_console) fn write_log(&mut self, arguments: fmt::Arguments<'_>) {
            let mut writer = QueueWriter(&mut self.queue);
            let _ = fmt::write(&mut writer, arguments);
            self.queue.push_slice_overwrite(b"\r\n");
            self.runner.wake();
        }
    }
}
