//! The queues of the serial console, its standard input and output devices
//! and its logger. A transport ([`super::usb`] or [`super::uart`]) moves the
//! bytes between these queues and the host.

use core::cell::RefCell;
use core::future::poll_fn;
use core::sync::atomic::{AtomicBool, Ordering};
use core::task::Poll;
use critical_section::Mutex;
use drivers_core::terminal::RingBuffer;
use embassy_sync::waitqueue::WakerRegistration;
use file_system::character_device::IS_A_TERMINAL;
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Operation, Size,
};
use io_error::{Kind, Result};
use shared::AnyByLayout;

use super::output::{OutputQueue, packet::PacketOutput};

#[cfg(feature = "terminal-interrupt")]
pub static INTERRUPT: drivers_core::terminal::TerminalInterrupt =
    drivers_core::terminal::TerminalInterrupt::new();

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

static INPUT_QUEUE: Mutex<RefCell<InputState>> = Mutex::new(RefCell::new(InputState::new()));
static OUTPUT_QUEUE: OutputQueue<PacketOutput<OUTPUT_QUEUE_CAPACITY>> =
    OutputQueue::new(PacketOutput::new_packet());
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
        OUTPUT_QUEUE.with(PacketOutput::wake_writers);
    }
}

/// Puts bytes from the host in the input queue, and waits while it is full.
pub(super) async fn receive(bytes: &[u8]) {
    #[cfg(feature = "terminal-interrupt")]
    let bytes = if let Some(rest) = INTERRUPT.receive(bytes) {
        critical_section::with(|section| {
            let mut input = INPUT_QUEUE.borrow(section).borrow_mut();
            input.queue.clear();
            input.reader_waker.wake();
        });
        rest
    } else {
        bytes
    };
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
            let room = poll_fn(|cx| {
                critical_section::with(|cs| {
                    let mut input = INPUT_QUEUE.borrow(cs).borrow_mut();
                    if input.queue.available_space() > 0 {
                        Poll::Ready(())
                    } else {
                        input.runner_waker.register(cx.waker());
                        Poll::Pending
                    }
                })
            });
            #[cfg(not(feature = "terminal-interrupt"))]
            room.await;
            // A selection can start while the receiver waits for room.
            // Keep raw transfers lossless and let slow readers drain the queue.
            #[cfg(feature = "terminal-interrupt")]
            if embassy_time::with_timeout(embassy_time::Duration::from_millis(200), room)
                .await
                .is_err()
                && INTERRUPT.active()
            {
                return;
            }
        }
    }
}

/// Moves output bytes to `packet`. Returns their count, and whether they fill
/// `packet` and empty the queue.
pub(super) fn take_output(packet: &mut [u8]) -> (usize, bool) {
    OUTPUT_QUEUE.with(|output| output.take_packet(packet))
}

/// Waits until the output queue holds bytes.
pub(super) async fn wait_for_output() {
    poll_fn(|context| OUTPUT_QUEUE.with(|output| output.poll_packet(context))).await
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

        OUTPUT_QUEUE.with(|output| {
            let connected = HOST_CONNECTED.load(Ordering::SeqCst);
            output.write_to_host(cx, buffer, connected).map(Ok)
        })
    }

    fn flush(&self, cx: &mut core::task::Context<'_>) -> Poll<Result<()>> {
        OUTPUT_QUEUE.with(|output| {
            let connected = HOST_CONNECTED.load(Ordering::SeqCst);
            output.flush_to_host(cx, connected).map(Ok)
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
            // Standard output and error share this registration.
            OUTPUT_QUEUE.with(PacketOutput::wake_writers);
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
        OUTPUT_QUEUE.with(|output| output.write_log(arguments));
    }

    fn flush(&self) {}
}

#[cfg(all(test, feature = "terminal-interrupt"))]
mod interrupt_tests {
    use super::*;
    use embassy_futures::join::join;
    use embassy_time::{Duration, Timer, with_timeout};

    async fn select(generation: u64) {
        poll_fn(|context| Poll::Ready(INTERRUPT.select(context, generation)))
            .await
            .unwrap();
    }

    #[task::test]
    async fn a_slow_reader_keeps_the_whole_paste() {
        let manager = task::get_instance();
        INTERRUPT.initialize(manager);
        let task = manager.get_current_task_identifier().await;
        select(manager.authority(task).unwrap().generation()).await;
        let mut received = [0; 640];
        let paste = [b'x'; 640];
        let read = async {
            for part in received.chunks_mut(64) {
                Timer::after_millis(2).await;
                let count = poll_fn(|context| StandardInDevice.read(context, part, 0))
                    .await
                    .unwrap();
                assert_eq!(count, part.len());
            }
        };
        let result = with_timeout(Duration::from_secs(1), join(receive(&paste), read)).await;
        select(0).await;
        assert_eq!(
            received.iter().filter(|byte| **byte == b'x').count(),
            paste.len()
        );
        result.unwrap();
    }

    #[task::test]
    async fn a_full_queue_before_selection_does_not_hide_the_interrupt() {
        let manager = task::get_instance();
        INTERRUPT.initialize(manager);
        let task = manager.get_current_task_identifier().await;
        let generation = manager.authority(task).unwrap().generation();
        let receiver = async {
            receive(&[b'x'; 200]).await;
            receive(b"\x03").await;
        };
        let command = async {
            Timer::after_millis(5).await;
            select(generation).await;
        };
        let result = with_timeout(Duration::from_millis(600), join(receiver, command)).await;
        select(0).await;
        critical_section::with(|section| {
            *INPUT_QUEUE.borrow(section).borrow_mut() = InputState::new()
        });
        result.unwrap();
        assert!(manager.take_interrupt(task).unwrap());
    }
}
