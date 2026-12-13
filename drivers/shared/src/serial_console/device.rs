//! The queues of the serial console, its standard input and output devices
//! and its logger. A transport ([`super::usb`] or [`super::uart`]) moves the
//! bytes between these queues and the host.

use core::cell::RefCell;
use core::future::poll_fn;
use core::sync::atomic::{AtomicBool, Ordering};
use core::task::Poll;
use critical_section::Mutex;
use embassy_sync::waitqueue::WakerRegistration;
use file_system::character_device::IS_A_TERMINAL;
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Operation, Size,
};
use io_error::{Kind, Result};
use shared::AnyByLayout;

use super::logic::{OverwriteOldest, QueueWriter, RingBuffer};

const INPUT_QUEUE_CAPACITY: usize = 128;
const OUTPUT_QUEUE_CAPACITY: usize = 1024;

struct InputState {
    queue: RingBuffer<INPUT_QUEUE_CAPACITY>,
    reader_waker: WakerRegistration,
    runner_waker: WakerRegistration,
}

impl InputState {
    const fn new() -> Self {
        Self {
            queue: RingBuffer::new(),
            reader_waker: WakerRegistration::new(),
            runner_waker: WakerRegistration::new(),
        }
    }
}

struct OutputState {
    queue: RingBuffer<OUTPUT_QUEUE_CAPACITY>,
    writer_waker: WakerRegistration,
    runner_waker: WakerRegistration,
}

impl OutputState {
    const fn new() -> Self {
        Self {
            queue: RingBuffer::new(),
            writer_waker: WakerRegistration::new(),
            runner_waker: WakerRegistration::new(),
        }
    }
}

static INPUT_QUEUE: Mutex<RefCell<InputState>> = Mutex::new(RefCell::new(InputState::new()));
static OUTPUT_QUEUE: Mutex<RefCell<OutputState>> = Mutex::new(RefCell::new(OutputState::new()));
static HOST_CONNECTED: AtomicBool = AtomicBool::new(false);
static HOST_SEEN: AtomicBool = AtomicBool::new(false);
static INITIALIZED: AtomicBool = AtomicBool::new(false);

/// Whether a host terminal has opened the port since the start.
pub fn host_seen() -> bool {
    HOST_SEEN.load(Ordering::Relaxed)
}

/// Reserves the console for one transport. Returns [`Kind::ResourceBusy`] when
/// a transport already has it: the queues are static, so there is one console.
pub(super) fn take() -> Result<()> {
    if INITIALIZED.swap(true, Ordering::SeqCst) {
        return Err(Kind::ResourceBusy);
    }
    Ok(())
}

/// Records whether a host reads the console. While it does, writers wait for
/// space in the output queue. While it does not, new output overwrites the
/// oldest bytes, so that nothing blocks on a closed port.
pub(super) fn set_host_connected(connected: bool) {
    if connected {
        HOST_SEEN.store(true, Ordering::Relaxed);
    }
    if HOST_CONNECTED.swap(connected, Ordering::SeqCst) && !connected {
        // Writers waiting on back-pressure fall back to dropping.
        critical_section::with(|cs| {
            OUTPUT_QUEUE.borrow(cs).borrow_mut().writer_waker.wake();
        });
    }
}

/// Puts bytes from the host in the input queue, and waits while it is full.
pub(super) async fn receive(bytes: &[u8]) {
    let mut offset = 0;
    while offset < bytes.len() {
        let written = critical_section::with(|cs| {
            let mut input = INPUT_QUEUE.borrow(cs).borrow_mut();
            let pushed = input.queue.push_slice(&bytes[offset..]);
            if pushed > 0 {
                input.reader_waker.wake();
            }
            pushed
        });
        offset += written;
        if offset < bytes.len() {
            poll_fn(|cx| {
                critical_section::with(|cs| {
                    let mut input = INPUT_QUEUE.borrow(cs).borrow_mut();
                    if input.queue.available_space() > 0 {
                        Poll::Ready(())
                    } else {
                        input.runner_waker.register(cx.waker());
                        Poll::Pending
                    }
                })
            })
            .await;
        }
    }
}

/// Moves output bytes to `packet`. Returns their count, and whether they fill
/// `packet` and empty the queue.
pub(super) fn take_output(packet: &mut [u8]) -> (usize, bool) {
    critical_section::with(|cs| {
        let mut output = OUTPUT_QUEUE.borrow(cs).borrow_mut();
        let popped = output.queue.pop_slice(packet);
        if popped > 0 {
            output.writer_waker.wake();
        }
        (popped, popped == packet.len() && output.queue.is_empty())
    })
}

/// Waits until the output queue holds bytes.
pub(super) async fn wait_for_output() {
    poll_fn(|cx| {
        critical_section::with(|cs| {
            let mut output = OUTPUT_QUEUE.borrow(cs).borrow_mut();
            if output.queue.is_empty() {
                output.runner_waker.register(cx.waker());
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
    })
    .await
}

/// VFS character device representing standard input from the serial console.
#[derive(Clone, Copy, Default)]
pub struct StandardInDevice;

impl DirectBaseOperations for StandardInDevice {
    fn read(
        &self,
        cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }

        critical_section::with(|cs| {
            let mut input = INPUT_QUEUE.borrow(cs).borrow_mut();
            if input.queue.is_empty() {
                input.reader_waker.register(cx.waker());
                Poll::Pending
            } else {
                let n = input.queue.pop_slice(buffer);
                input.runner_waker.wake();
                Poll::Ready(Ok(n))
            }
        })
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        _buffer: &[u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        Poll::Ready(Err(Kind::Unsupported))
    }

    fn flush(&self, _cx: &mut core::task::Context<'_>) -> Poll<Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn control(
        &self,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        _input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        match command {
            IS_A_TERMINAL::IDENTIFIER => {
                let output: &mut u8 = IS_A_TERMINAL::cast_output(output)?;
                *output = 1;
                Poll::Ready(Ok(()))
            }
            _ => Poll::Ready(Err(Kind::Unsupported)),
        }
    }

    fn cancel_operation(&self, operation: Operation) {
        if operation == Operation::Read {
            critical_section::with(|cs| {
                let mut input = INPUT_QUEUE.borrow(cs).borrow_mut();
                // A spurious wake is harmless; dropping the registration could
                // strand another reader.
                input.reader_waker.wake();
            });
        }
    }
}

impl MountOperations for StandardInDevice {}
impl DirectCharacterDevice for StandardInDevice {}

/// VFS character device representing standard output and standard error over
/// the serial console.
#[derive(Clone, Copy, Default)]
pub struct StandardOutDevice;

impl DirectBaseOperations for StandardOutDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        _buffer: &mut [u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        Poll::Ready(Err(Kind::Unsupported))
    }

    fn write(
        &self,
        cx: &mut core::task::Context<'_>,
        buffer: &[u8],
        _absolute_position: Size,
    ) -> Poll<Result<usize>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }

        critical_section::with(|cs| {
            let mut output = OUTPUT_QUEUE.borrow(cs).borrow_mut();
            let host_connected = HOST_CONNECTED.load(Ordering::SeqCst);

            if host_connected {
                if output.queue.is_full() {
                    output.writer_waker.register(cx.waker());
                    Poll::Pending
                } else {
                    let n = output.queue.push_slice(buffer);
                    output.runner_waker.wake();
                    Poll::Ready(Ok(n))
                }
            } else {
                let n = output.queue.push_slice_overwrite(buffer);
                output.runner_waker.wake();
                Poll::Ready(Ok(n))
            }
        })
    }

    fn flush(&self, cx: &mut core::task::Context<'_>) -> Poll<Result<()>> {
        critical_section::with(|cs| {
            let mut output = OUTPUT_QUEUE.borrow(cs).borrow_mut();
            let host_connected = HOST_CONNECTED.load(Ordering::SeqCst);

            if !host_connected || output.queue.is_empty() {
                Poll::Ready(Ok(()))
            } else {
                output.writer_waker.register(cx.waker());
                Poll::Pending
            }
        })
    }

    fn control(
        &self,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        _input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        match command {
            IS_A_TERMINAL::IDENTIFIER => {
                let output: &mut u8 = IS_A_TERMINAL::cast_output(output)?;
                *output = 1;
                Poll::Ready(Ok(()))
            }
            _ => Poll::Ready(Err(Kind::Unsupported)),
        }
    }

    fn cancel_operation(&self, operation: Operation) {
        if operation == Operation::Write || operation == Operation::Flush {
            critical_section::with(|cs| {
                let mut output = OUTPUT_QUEUE.borrow(cs).borrow_mut();
                // Standard output and error share this registration: wake rather
                // than drop what may be the other writer's.
                output.writer_waker.wake();
            });
        }
    }
}

impl MountOperations for StandardOutDevice {}
impl DirectCharacterDevice for StandardOutDevice {}

/// Logger type implementing `log::LoggerTrait` formatting into the device-to-host queue.
#[derive(Clone, Copy, Default)]
pub struct Logger;

pub static LOGGER: Logger = Logger;

impl log::LoggerTrait for Logger {
    fn enabled(&self, level: log::Level) -> bool {
        match level {
            log::Level::Error => true,
            log::Level::Warning => true,
            log::Level::Information => true,
            log::Level::Debug => false,
            log::Level::Trace => false,
        }
    }

    fn write(&self, arguments: core::fmt::Arguments) {
        critical_section::with(|cs| {
            let mut output = OUTPUT_QUEUE.borrow(cs).borrow_mut();
            let mut writer = QueueWriter(&mut output.queue);
            let _ = core::fmt::write(&mut writer, arguments);
            output.queue.push_slice_overwrite(b"\r\n");
            output.runner_waker.wake();
        });
    }

    fn flush(&self) {}
}
