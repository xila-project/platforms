use core::{fmt, task::Context, time::Duration};

use drivers_core::terminal::{EchoBuffer, EchoSink};
use embassy_sync::waitqueue::MultiWakerRegistration;

use super::{OutputQueue, OutputState, Poll};
use crate::serial_console::{LogAdmission, LogGate, LogImportance};

/// Output for consoles that wait for space and track completion of writes.
pub type LineOutput<const CAPACITY: usize, const WAITERS: usize, PortState = ()> =
    OutputState<CAPACITY, MultiWakerRegistration<WAITERS>, LineState<PortState>>;

/// Where the last queued byte left the line. The first variant is zero, so
/// that an empty queue takes no flash memory.
#[derive(Clone, Copy, PartialEq)]
enum Position {
    Start,
    AfterCarriageReturn,
    Inside,
}

#[doc(hidden)]
pub struct LineState<PortState> {
    log_gate: LogGate,
    transmitting: bool,
    position: Position,
    port_state: PortState,
}

impl<const CAPACITY: usize, const WAITERS: usize, PortState>
    LineOutput<CAPACITY, WAITERS, PortState>
{
    /// Creates an empty queue. Pass a zero-initialized port state so that the
    /// queue occupies no flash memory.
    pub const fn new_line(port_state: PortState) -> Self {
        Self::new(
            MultiWakerRegistration::new(),
            LineState {
                log_gate: LogGate::new(),
                transmitting: false,
                position: Position::Start,
                port_state,
            },
        )
    }

    /// Port state protected by the same critical section as the queue.
    pub fn port_state(&mut self) -> &mut PortState {
        &mut self.mode.port_state
    }

    /// Sets log admission for the current console session.
    pub fn set_interactive(&mut self, interactive: bool, now: Duration) {
        self.mode.log_gate.set_interactive(interactive, now);
    }

    fn push(&mut self, bytes: &[u8]) -> usize {
        let written = self.queue.push_slice(bytes);
        if written != 0 {
            self.mode.position = match bytes[written - 1] {
                b'\n' => Position::Start,
                b'\r' => Position::AfterCarriageReturn,
                _ => Position::Inside,
            };
        }
        written
    }

    /// Queues a complete line, starting on a new line if necessary.
    pub fn push_line(&mut self, bytes: &[u8]) -> bool {
        let separator: &[u8] = if self.mode.position == Position::Inside {
            b"\r\n"
        } else {
            b""
        };
        if self.queue.available_space() < separator.len() + bytes.len() + 2 {
            return false;
        }
        self.push(separator);
        self.push(bytes);
        self.push(b"\r\n");
        true
    }

    /// Queues bytes, or waits for enough space to keep a carriage return and
    /// line feed together.
    pub fn write(&mut self, context: &Context<'_>, bytes: &[u8]) -> Poll<usize> {
        if self.queue.available_space() < bytes.len().min(2) {
            return self.wait_for_writer(context);
        }
        let written = self.push(bytes);
        self.wake_runner();
        Poll::Ready(written)
    }

    /// Registers a writer that is waiting for space.
    pub fn wait_for_writer(&mut self, context: &Context<'_>) -> Poll<usize> {
        self.writers.register(context.waker());
        Poll::Pending
    }

    /// Whether all queued bytes have reached the port.
    pub const fn is_idle(&self) -> bool {
        self.is_empty() && !self.mode.transmitting
    }

    /// Waits for queued bytes to reach the port.
    pub fn flush(&mut self, context: &Context<'_>) -> Poll<()> {
        if self.is_idle() {
            Poll::Ready(())
        } else {
            self.writers.register(context.waker());
            Poll::Pending
        }
    }

    /// Wakes writers when a write or flush is cancelled.
    pub fn wake_writers(&mut self) {
        self.writers.wake();
    }

    /// Wakes the transport after queuing bytes.
    pub fn wake_runner(&mut self) {
        self.runner.wake();
    }

    /// Takes the next bytes to transmit, or waits for output.
    pub fn poll_next(&mut self, context: &Context<'_>, buffer: &mut [u8]) -> Poll<usize> {
        let count = self.queue.pop_slice(buffer);
        if count == 0 {
            self.register_runner(context);
            return Poll::Pending;
        }
        self.mode.transmitting = true;
        self.wake_writers();
        Poll::Ready(count)
    }

    /// Marks the bytes taken from the queue as sent.
    pub fn finish_transmission(&mut self) {
        self.mode.transmitting = false;
        self.wake_writers();
    }
}

/// A message formatted into a bounded buffer before it enters the queue.
pub struct LogMessage<const CAPACITY: usize>(EchoBuffer<CAPACITY>);

impl<const CAPACITY: usize> LogMessage<CAPACITY> {
    /// Formats a message, keeping the prefix that fits into the buffer.
    pub fn format(arguments: fmt::Arguments<'_>) -> Self {
        let mut message = Self(EchoBuffer::new());
        let _ = fmt::write(&mut message, arguments);
        message
    }

    /// Returns the formatted bytes.
    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl<const CAPACITY: usize> fmt::Write for LogMessage<CAPACITY> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0.emit(text.as_bytes());
        Ok(())
    }
}

impl<const CAPACITY: usize, const WAITERS: usize, PortState>
    OutputQueue<LineOutput<CAPACITY, WAITERS, PortState>>
{
    /// Formats and queues an information message.
    #[inline]
    pub fn log_message<const MESSAGE_CAPACITY: usize, const COLORED: bool>(
        &self,
        now: Duration,
        arguments: fmt::Arguments<'_>,
    ) {
        self.emit::<MESSAGE_CAPACITY, COLORED>(now, LogImportance::Information, arguments);
    }

    /// Formats and queues a record at its log level.
    #[inline]
    pub fn log_record<const MESSAGE_CAPACITY: usize, const COLORED: bool>(
        &self,
        now: Duration,
        record: &log::Record<'_>,
    ) {
        let importance = match record.level {
            log::Level::Error | log::Level::Warning => LogImportance::Problem,
            log::Level::Debug if COLORED => LogImportance::Problem,
            _ => LogImportance::Information,
        };
        if COLORED {
            let (letter, color) = match record.level {
                log::Level::Error => ("E", "\x1b[0;41m"),
                log::Level::Warning => ("W", "\x1b[0;43m"),
                log::Level::Information => ("I", "\x1b[0;46m"),
                log::Level::Debug => ("D", "\x1b[0;42m"),
                log::Level::Trace => ("T", "\x1b[0;100m"),
            };
            self.emit::<MESSAGE_CAPACITY, COLORED>(
                now,
                importance,
                format_args!(
                    "{color} {letter} \x1b[0m | \x1b[0;1m{}\x1b[0m | {}",
                    record.target, record.arguments
                ),
            );
        } else {
            let letter = match record.level {
                log::Level::Error => 'E',
                log::Level::Warning => 'W',
                log::Level::Information => 'I',
                log::Level::Debug => 'D',
                log::Level::Trace => 'T',
            };
            self.emit::<MESSAGE_CAPACITY, COLORED>(
                now,
                importance,
                format_args!("{letter} | {} | {}", record.target, record.arguments),
            );
        }
    }

    fn emit<const MESSAGE_CAPACITY: usize, const COLORED: bool>(
        &self,
        now: Duration,
        importance: LogImportance,
        arguments: fmt::Arguments<'_>,
    ) {
        let admission = self.with(|output| output.mode.log_gate.admit(importance, now));
        let LogAdmission::Write { dropped } = admission else {
            return;
        };
        let message = LogMessage::<MESSAGE_CAPACITY>::format(arguments);
        // The text and a decimal u32 fit in 64 bytes.
        let note = if dropped == 0 {
            LogMessage(EchoBuffer::new())
        } else {
            LogMessage::<64>::format(format_args!("({dropped} log messages were dropped)"))
        };
        self.with(|output| {
            let note_written = dropped == 0 || output.push_line(note.as_bytes());
            let message_written = note_written && output.push_line(message.as_bytes());
            if COLORED && ((dropped != 0 && note_written) || message_written) {
                output.wake_runner();
            }
            let lost = if note_written { 0 } else { dropped } + u32::from(!message_written);
            if lost != 0 {
                output.mode.log_gate.record_dropped(lost);
            }
            if !COLORED {
                output.wake_runner();
            }
        });
    }
}

#[cfg(feature = "improv")]
impl<const CAPACITY: usize, const WAITERS: usize, PortState>
    LineOutput<CAPACITY, WAITERS, PortState>
{
    /// Queues a complete binary frame after a line feed, because Improv
    /// clients split their input at line feeds. A lone carriage return thus
    /// gets one. Waits if the frame and any leading line ending do not fit.
    /// The frame gets no trailing bytes.
    pub fn write_frame(&mut self, context: &Context<'_>, frame: &[u8]) -> Poll<()> {
        let separator: &[u8] = match self.mode.position {
            Position::Start => b"",
            Position::AfterCarriageReturn => b"\n",
            Position::Inside => b"\r\n",
        };
        if self.queue.available_space() < separator.len() + frame.len() {
            self.writers.register(context.waker());
            return Poll::Pending;
        }
        self.push(separator);
        self.push(frame);
        self.wake_runner();
        Poll::Ready(())
    }
}

#[cfg(all(test, feature = "improv"))]
mod tests {
    use core::task::Waker;

    use super::*;

    #[test]
    fn binary_frame_waits_for_space_and_has_no_trailing_line_ending() {
        let context = Context::from_waker(Waker::noop());
        let mut output = LineOutput::<8, 1>::new_line(());
        let mut bytes = [0; 8];

        assert_eq!(output.write(&context, b"shell "), Poll::Ready(6));
        assert_eq!(output.write_frame(&context, b"\0"), Poll::Pending);
        assert_eq!(output.poll_next(&context, &mut bytes), Poll::Ready(6));
        assert_eq!(&bytes[..6], b"shell ");

        assert_eq!(output.write_frame(&context, b"\0"), Poll::Ready(()));
        assert_eq!(output.poll_next(&context, &mut bytes), Poll::Ready(3));
        assert_eq!(&bytes[..3], b"\r\n\0");
    }

    #[test]
    fn binary_frame_follows_a_line_feed() {
        let context = Context::from_waker(Waker::noop());
        let mut output = LineOutput::<8, 1>::new_line(());
        let mut bytes = [0; 8];

        for (before, expected) in [
            (&b""[..], &b"F"[..]),
            (b"a\n", b"a\nF"),
            (b"a\r", b"a\r\nF"),
            (b"a", b"a\r\nF"),
        ] {
            if !before.is_empty() {
                assert_eq!(output.write(&context, before), Poll::Ready(before.len()));
            }
            assert_eq!(output.write_frame(&context, b"F"), Poll::Ready(()));
            assert_eq!(
                output.poll_next(&context, &mut bytes),
                Poll::Ready(expected.len())
            );
            assert_eq!(&bytes[..expected.len()], expected);
            // End the line for the next case.
            assert_eq!(output.write(&context, b"\n"), Poll::Ready(1));
            assert_eq!(output.poll_next(&context, &mut bytes), Poll::Ready(1));
        }
    }
}
