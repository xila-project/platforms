//! Serial console over an `embedded-io-async` serial port.
//!
//! [`run`] moves bytes between the port and two queues. The character devices
//! and the logger use the queues, so they never wait for the port.
//!
//! The logger shares the console with the interactive session. Call
//! [`set_interactive`] once a session can read the console: from then on,
//! informational messages are left out, and warnings and errors are rate limited
//! (see [`LogGate`]).

use core::{
    cell::RefCell,
    fmt,
    future::poll_fn,
    task::{Context, Poll},
};

use critical_section::Mutex;
use drivers_shared::devices::terminal::{
    EchoBuffer, EchoSink, LogAdmission, LogGate, LogImportance, RingBuffer,
};
use embassy_futures::join::join;
use embassy_sync::waitqueue::{MultiWakerRegistration, WakerRegistration};
use embedded_io_async::{Read, Write};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Operation, Size, character_device::IS_A_TERMINAL,
};
use io_error::{Kind, Result};
use shared::AnyByLayout;

const INPUT_CAPACITY: usize = 128;
/// Room for the boot messages: at 115,200 baud, the port empties it in 90 ms.
const OUTPUT_CAPACITY: usize = 1024;
const TRANSFER_SIZE: usize = 32;
/// Tasks that can wait on one queue at the same time.
const WAITERS: usize = 4;

struct InputState {
    queue: RingBuffer<INPUT_CAPACITY>,
    readers: MultiWakerRegistration<WAITERS>,
}

struct OutputState {
    queue: RingBuffer<OUTPUT_CAPACITY>,
    writers: MultiWakerRegistration<WAITERS>,
    runner: WakerRegistration,
    transmitting: bool,
    /// Whether the last queued byte did not end a line.
    in_line: bool,
    log_gate: LogGate,
}

impl OutputState {
    fn push(&mut self, bytes: &[u8]) -> usize {
        let written = self.queue.push_slice(bytes);
        if written != 0 {
            self.in_line = !matches!(bytes[written - 1], b'\n' | b'\r');
        }
        written
    }

    /// Queues `bytes` and a line ending when they fit entirely, starting on a
    /// new line when the console is in the middle of one.
    fn push_line(&mut self, bytes: &[u8]) -> bool {
        let separator: &[u8] = if self.in_line { b"\r\n" } else { b"" };
        if self.queue.available_space() < separator.len() + bytes.len() + 2 {
            return false;
        }
        self.push(separator);
        self.push(bytes);
        self.push(b"\r\n");
        true
    }
}

static INPUT: Mutex<RefCell<InputState>> = Mutex::new(RefCell::new(InputState {
    queue: RingBuffer::new(),
    readers: MultiWakerRegistration::new(),
}));
// All zero at the start, so that the queue takes no flash memory (`.bss`).
static OUTPUT: Mutex<RefCell<OutputState>> = Mutex::new(RefCell::new(OutputState {
    queue: RingBuffer::new(),
    writers: MultiWakerRegistration::new(),
    runner: WakerRegistration::new(),
    transmitting: false,
    in_line: false,
    log_gate: LogGate::new(),
}));

fn with_input<T>(function: impl FnOnce(&mut InputState) -> T) -> T {
    critical_section::with(|section| function(&mut INPUT.borrow(section).borrow_mut()))
}

fn with_output<T>(function: impl FnOnce(&mut OutputState) -> T) -> T {
    critical_section::with(|section| function(&mut OUTPUT.borrow(section).borrow_mut()))
}

fn terminal_control(
    command: ControlCommandIdentifier,
    output: &mut AnyByLayout,
) -> Poll<Result<()>> {
    match command {
        IS_A_TERMINAL::IDENTIFIER => {
            *IS_A_TERMINAL::cast_output(output)? = 1;
            Poll::Ready(Ok(()))
        }
        _ => Poll::Ready(Err(Kind::Unsupported)),
    }
}

/// Raw standard input from the serial port.
#[derive(Clone, Copy, Default)]
pub struct StandardInputDevice;

impl DirectBaseOperations for StandardInputDevice {
    fn read(&self, context: &mut Context<'_>, buffer: &mut [u8], _: Size) -> Poll<Result<usize>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        with_input(|input| {
            if input.queue.is_empty() {
                input.readers.register(context.waker());
                return Poll::Pending;
            }
            Poll::Ready(Ok(input.queue.pop_slice(buffer)))
        })
    }

    fn write(&self, _: &mut Context<'_>, _: &[u8], _: Size) -> Poll<Result<usize>> {
        Poll::Ready(Err(Kind::Unsupported))
    }

    fn flush(&self, _: &mut Context<'_>) -> Poll<Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        _: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        terminal_control(command, output)
    }

    fn cancel_operation(&self, operation: Operation) {
        if operation == Operation::Read {
            with_input(|input| input.readers.wake());
        }
    }
}

impl MountOperations for StandardInputDevice {}
impl DirectCharacterDevice for StandardInputDevice {}

/// Raw standard output and error to the serial port. A write waits while the
/// queue is full.
#[derive(Clone, Copy, Default)]
pub struct StandardOutputDevice;

impl DirectBaseOperations for StandardOutputDevice {
    fn read(&self, _: &mut Context<'_>, _: &mut [u8], _: Size) -> Poll<Result<usize>> {
        Poll::Ready(Err(Kind::Unsupported))
    }

    fn write(&self, context: &mut Context<'_>, buffer: &[u8], _: Size) -> Poll<Result<usize>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        with_output(|output| {
            // Give the shared output device room to write a translated
            // carriage return and line feed together.
            if output.queue.available_space() < buffer.len().min(2) {
                output.writers.register(context.waker());
                return Poll::Pending;
            }
            let written = output.push(buffer);
            output.runner.wake();
            Poll::Ready(Ok(written))
        })
    }

    fn flush(&self, context: &mut Context<'_>) -> Poll<Result<()>> {
        with_output(|output| {
            if output.queue.is_empty() && !output.transmitting {
                Poll::Ready(Ok(()))
            } else {
                output.writers.register(context.waker());
                Poll::Pending
            }
        })
    }

    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        _: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        terminal_control(command, output)
    }

    fn cancel_operation(&self, operation: Operation) {
        if matches!(operation, Operation::Write | Operation::Flush) {
            with_output(|output| output.writers.wake());
        }
    }
}

impl MountOperations for StandardOutputDevice {}
impl DirectCharacterDevice for StandardOutputDevice {}

struct LogMessage(EchoBuffer<192>);

impl fmt::Write for LogMessage {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0.emit(text.as_bytes());
        Ok(())
    }
}

/// Logger that queues serial output without waiting for the port.
pub struct Logger;

pub static LOGGER: Logger = Logger;

fn monotonic_now() -> core::time::Duration {
    core::time::Duration::from_micros(embassy_time::Instant::now().as_micros())
}

/// Tells the logger whether an interactive session uses the console. See the
/// module documentation.
pub fn set_interactive(interactive: bool) {
    let now = monotonic_now();
    with_output(|output| output.log_gate.set_interactive(interactive, now));
}

impl Logger {
    fn emit(&self, importance: LogImportance, arguments: fmt::Arguments<'_>) {
        let now = monotonic_now();
        let admission = with_output(|output| output.log_gate.admit(importance, now));
        let LogAdmission::Write { dropped } = admission else {
            return;
        };
        let mut message = LogMessage(EchoBuffer::new());
        let _ = fmt::write(&mut message, arguments);
        with_output(|output| {
            // A full queue drops the message. The gate counts it, and the
            // next message that fits reports the count.
            let mut note = LogMessage(EchoBuffer::new());
            if dropped != 0 {
                let _ = fmt::write(
                    &mut note,
                    format_args!("({dropped} log messages were dropped)"),
                );
            }
            let note_written = dropped == 0 || output.push_line(note.0.as_bytes());
            let message_written = note_written && output.push_line(message.0.as_bytes());
            let lost = if note_written { 0 } else { dropped } + u32::from(!message_written);
            if lost != 0 {
                output.log_gate.record_dropped(lost);
            }
            output.runner.wake();
        });
    }
}

impl log::LoggerTrait for Logger {
    fn enabled(&self, level: log::Level) -> bool {
        log::LevelFilter::Information.enables(level)
    }

    fn write(&self, arguments: fmt::Arguments<'_>) {
        self.emit(LogImportance::Information, arguments);
    }

    fn log(&self, record: &log::Record<'_>) {
        // The same layout as the default of Core, which this method replaces to
        // learn the level of the message.
        let (letter, importance) = match record.level {
            log::Level::Error => ('E', LogImportance::Problem),
            log::Level::Warning => ('W', LogImportance::Problem),
            log::Level::Information => ('I', LogImportance::Information),
            log::Level::Debug => ('D', LogImportance::Information),
            log::Level::Trace => ('T', LogImportance::Information),
        };
        self.emit(
            importance,
            format_args!("{letter} | {} | {}", record.target, record.arguments),
        );
    }
}

/// Moves bytes between the serial port and the queues. It does not return.
pub async fn run(receive: impl Read, transmit: impl Write) -> ! {
    let (never, _) = join(receive_bytes(receive), transmit_bytes(transmit)).await;
    never
}

async fn receive_bytes(mut receive: impl Read) -> ! {
    let mut buffer = [0; TRANSFER_SIZE];
    loop {
        // A framing, noise or overrun error loses bytes. The port continues.
        let Ok(count) = receive.read(&mut buffer).await else {
            continue;
        };
        with_input(|input| {
            // Keep the queued bytes and drop the new bytes that do not fit.
            if input.queue.push_slice(&buffer[..count]) != 0 {
                input.readers.wake();
            }
        });
    }
}

/// Waits for queued output and moves it to `buffer`.
async fn next_output(buffer: &mut [u8]) -> usize {
    poll_fn(|context| {
        with_output(|output| {
            let count = output.queue.pop_slice(buffer);
            if count == 0 {
                output.runner.register(context.waker());
                return Poll::Pending;
            }
            output.transmitting = true;
            output.writers.wake();
            Poll::Ready(count)
        })
    })
    .await
}

async fn transmit_bytes(mut transmit: impl Write) -> ! {
    let mut buffer = [0; TRANSFER_SIZE];
    loop {
        let count = next_output(&mut buffer).await;
        // A UART write and flush cannot fail.
        let _ = transmit.write_all(&buffer[..count]).await;
        if with_output(|output| !output.queue.is_empty()) {
            continue;
        }
        let _ = transmit.flush().await;
        with_output(|output| {
            output.transmitting = false;
            output.writers.wake();
        });
    }
}

#[cfg(all(test, not(target_os = "none")))]
mod tests {
    use super::*;
    use core::{future::Future, pin::pin, task::Waker};
    use std::vec::Vec;

    /// Receives its bytes once, then stays silent.
    struct Receive<'a>(&'a [u8]);
    /// Records what the console transmits.
    struct Transmit<'a>(&'a RefCell<Vec<u8>>);

    impl embedded_io_async::ErrorType for Receive<'_> {
        type Error = core::convert::Infallible;
    }

    impl Read for Receive<'_> {
        async fn read(&mut self, buffer: &mut [u8]) -> core::result::Result<usize, Self::Error> {
            if self.0.is_empty() {
                core::future::pending::<()>().await;
            }
            let count = self.0.len().min(buffer.len());
            buffer[..count].copy_from_slice(&self.0[..count]);
            self.0 = &self.0[count..];
            Ok(count)
        }
    }

    impl embedded_io_async::ErrorType for Transmit<'_> {
        type Error = core::convert::Infallible;
    }

    impl Write for Transmit<'_> {
        async fn write(&mut self, buffer: &[u8]) -> core::result::Result<usize, Self::Error> {
            self.0.borrow_mut().extend_from_slice(buffer);
            Ok(buffer.len())
        }

        async fn flush(&mut self) -> core::result::Result<(), Self::Error> {
            Ok(())
        }
    }

    /// Runs the console until it waits.
    fn poll_once(input: &[u8], output: &RefCell<Vec<u8>>) {
        let future = pin!(run(Receive(input), Transmit(output)));
        let _ = future.poll(&mut Context::from_waker(Waker::noop()));
    }

    // The queues are global: one test covers them, so that tests do not share
    // their state.
    #[test]
    fn bytes_cross_the_console_in_both_directions() {
        let mut context = Context::from_waker(Waker::noop());
        let mut buffer = [0; 16];

        assert!(
            StandardInputDevice
                .read(&mut context, &mut buffer, 0)
                .is_pending()
        );
        assert_eq!(
            StandardOutputDevice.write(&mut context, b"login: ", 0),
            Poll::Ready(Ok(7))
        );
        assert!(StandardOutputDevice.flush(&mut context).is_pending());
        // A log line starts on its own line.
        log::LoggerTrait::write(&LOGGER, format_args!("ready"));

        let output = RefCell::new(Vec::new());
        poll_once(b"admin\r", &output);

        assert_eq!(output.borrow().as_slice(), b"login: \r\nready\r\n");
        assert_eq!(
            StandardOutputDevice.flush(&mut context),
            Poll::Ready(Ok(()))
        );
        assert_eq!(
            StandardInputDevice.read(&mut context, &mut buffer, 0),
            Poll::Ready(Ok(6))
        );
        assert_eq!(&buffer[..6], b"admin\r");

        // A full queue makes a writer wait, and the logger drops its message.
        let filler = [b'x'; OUTPUT_CAPACITY];
        assert_eq!(
            StandardOutputDevice.write(&mut context, &filler, 0),
            Poll::Ready(Ok(OUTPUT_CAPACITY))
        );
        assert!(
            StandardOutputDevice
                .write(&mut context, b"y", 0)
                .is_pending()
        );
        log::LoggerTrait::write(&LOGGER, format_args!("lost"));

        output.borrow_mut().clear();
        poll_once(b"", &output);
        assert_eq!(output.borrow().len(), OUTPUT_CAPACITY);

        output.borrow_mut().clear();
        log::LoggerTrait::write(&LOGGER, format_args!("next"));
        poll_once(b"", &output);
        assert_eq!(
            output.borrow().as_slice(),
            b"\r\n(1 log messages were dropped)\r\nnext\r\n"
        );
    }
}
