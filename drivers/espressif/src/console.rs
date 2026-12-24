//! Asynchronous serial console using esp-hal's interrupt-driven transmit and
//! receive halves. The peripheral adapter owns a blocking driver and cannot
//! register a waker or wait asynchronously for transmission to complete.
//!
//! The console runs over a UART or, on chips that have one, over the built-in
//! USB Serial/JTAG controller, for boards whose USB port has no USB to UART
//! bridge. On the ESP32-S3, `usb-serial` runs the console over CDC-ACM on the
//! USB OTG controller. Both controllers share the chip's USB PHY.
//!
//! The UART receives in its interrupt handler, not in the console task. USB has
//! flow control, so the other transports receive in the console task.
//!
//! The logger shares the console with the interactive session. Call
//! [`set_interactive`] once a session can read the console: from then on,
//! informational messages are left out and warnings and errors are rate limited
//! (see [`drivers_shared::devices::terminal::LogGate`]). A message always
//! starts on its own line.

#[cfg(feature = "improv")]
pub(crate) mod improv;
mod interrupt_task;
mod main_stack;

use core::{
    cell::{Cell, RefCell},
    fmt,
    future::{Future, poll_fn},
    pin::Pin,
    task::{Context, Poll},
};

use critical_section::Mutex;
use drivers_shared::devices::terminal::{RingBuffer, TerminalInputDevice, TerminalOutputDevice};
use drivers_shared::serial_console::output::{LineOutput, LogMessage, OutputQueue};
use embassy_futures::select::{Either, select};
use embassy_sync::waitqueue::MultiWakerRegistration;
use esp_hal::{
    Async, Blocking,
    time::Instant,
    uart::{RxError, Uart, UartRx, UartTx},
};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Operation, Size, character_device::IS_A_TERMINAL,
};
use io_error::{Kind, Result};
use shared::AnyByLayout;

#[cfg(feature = "terminal-interrupt")]
pub static INTERRUPT: drivers_shared::devices::TerminalInterrupt =
    drivers_shared::devices::TerminalInterrupt::new();

const INPUT_CAPACITY: usize = 256;
/// Room for the whole boot report: a USB Serial/JTAG console only transmits
/// once the host opens the port, which can be seconds after a reset.
const OUTPUT_CAPACITY: usize = 4096;
const TRANSFER_SIZE: usize = 64;
const WAITERS: usize = 8;
const LOG_MESSAGE_CAPACITY: usize = 256;

struct InputState {
    queue: RingBuffer<INPUT_CAPACITY>,
    readers: MultiWakerRegistration<WAITERS>,
    /// Input was lost since the last read.
    overflowed: bool,
    /// Time of the last warning, in milliseconds. An `Instant` has an 8-byte
    /// alignment, which makes this static larger.
    last_warning: Option<u32>,
}

impl InputState {
    /// Records lost input. A reader reports it, because the caller can be an
    /// interrupt handler, which must not format a log message.
    fn record_overflow(&mut self) {
        self.overflowed = true;
        self.readers.wake();
    }

    /// Returns whether to warn about lost input now: at most once a second.
    /// A loss within a second of the previous warning is reported only if
    /// another loss occurs later.
    fn take_overflow_warning(&mut self) -> bool {
        if !core::mem::take(&mut self.overflowed) {
            return false;
        }
        // The counter wraps after 49 days. Only the difference matters.
        let now = Instant::now().duration_since_epoch().as_millis() as u32;
        let due = self
            .last_warning
            .is_none_or(|previous| now.wrapping_sub(previous) >= 1000);
        if due {
            self.last_warning = Some(now);
        }
        due
    }
}

static INITIALIZED: Mutex<Cell<bool>> = Mutex::new(Cell::new(false));
static INPUT: Mutex<RefCell<InputState>> = Mutex::new(RefCell::new(InputState {
    queue: RingBuffer::new(),
    readers: MultiWakerRegistration::new(),
    overflowed: false,
    last_warning: None,
}));
// All zero at startup, so the queue takes no flash memory.
type Output = LineOutput<OUTPUT_CAPACITY, WAITERS, bool>;
static OUTPUT: OutputQueue<Output> = OutputQueue::new(Output::new_line(false));

fn with_input<T>(function: impl FnOnce(&mut InputState) -> T) -> T {
    critical_section::with(|section| function(&mut INPUT.borrow(section).borrow_mut()))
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

// Not inlined: this path is rare, and each caller of `read` would hold a copy.
#[cold]
#[inline(never)]
fn warn_overflow() {
    log::warning!("Serial console input overflowed and dropped bytes");
}

/// Raw standard input from the serial port.
#[derive(Clone, Copy, Default)]
pub struct StandardInputDevice;

impl DirectBaseOperations for StandardInputDevice {
    fn read(&self, context: &mut Context<'_>, buffer: &mut [u8], _: Size) -> Poll<Result<usize>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }

        let (result, warning) = with_input(|input| {
            let warning = input.take_overflow_warning();
            if input.queue.is_empty() {
                input.readers.register(context.waker());
                return (Poll::Pending, warning);
            }
            (Poll::Ready(Ok(input.queue.pop_slice(buffer))), warning)
        });
        // Outside the critical section of `with_input`.
        #[cfg(any(
            feature = "esp32c3",
            feature = "esp32c5",
            feature = "esp32c6",
            feature = "esp32c61",
            feature = "esp32h2",
            feature = "esp32p4",
            feature = "esp32s3",
            feature = "esp32s31",
        ))]
        if result.is_ready() {
            usb_serial_jtag::RECEIVER.wake();
        }
        if warning {
            warn_overflow();
        }
        result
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

/// Raw standard output and error to the serial port.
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

        OUTPUT.with(|output| {
            if *output.port_state() && !push_main_stack_report(output) {
                return output.wait_for_writer(context).map(Ok);
            }
            output.write(context, buffer).map(Ok)
        })
    }

    fn flush(&self, context: &mut Context<'_>) -> Poll<Result<()>> {
        OUTPUT.with(|output| output.flush(context).map(Ok))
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
            OUTPUT.with(Output::wake_writers);
        }
    }
}

impl MountOperations for StandardOutputDevice {}
impl DirectCharacterDevice for StandardOutputDevice {}

/// Creates the standard input device with shared line editing and echo.
pub const fn standard_input() -> TerminalInputDevice<StandardInputDevice, StandardOutputDevice> {
    TerminalInputDevice::new(StandardInputDevice, StandardOutputDevice)
}

/// Creates the standard output device with serial line ending conversion.
pub const fn standard_output() -> TerminalOutputDevice<StandardOutputDevice> {
    TerminalOutputDevice::new(StandardOutputDevice)
}

/// Logger that queues serial output without waiting for the port.
pub struct Logger;

pub static LOGGER: Logger = Logger;

#[cfg(feature = "debug-log")]
const MAXIMUM_LEVEL: log::LevelFilter = log::LevelFilter::Debug;
#[cfg(not(feature = "debug-log"))]
const MAXIMUM_LEVEL: log::LevelFilter = log::LevelFilter::Information;

/// Returns the most verbose log level accepted by [`LOGGER`]: debug with the
/// `debug-log` feature, information otherwise.
pub const fn maximum_level() -> log::LevelFilter {
    MAXIMUM_LEVEL
}

fn monotonic_now() -> core::time::Duration {
    core::time::Duration::from_micros(Instant::now().duration_since_epoch().as_micros())
}

/// Starts main stack measurement early in application startup, after esp-hal
/// has installed its stack guard.
pub fn paint_main_stack() {
    main_stack::paint();
}

/// Reports the main stack high-water mark ahead of the next console output.
/// Call it before each console shell starts: ending a shell then shows the
/// current mark.
pub fn request_main_stack_report() {
    OUTPUT.with(|output| *output.port_state() = true);
}

/// Tells the logger whether an interactive session uses the console. See the
/// module documentation.
pub fn set_interactive(interactive: bool) {
    let now = monotonic_now();
    OUTPUT.with(|output| output.set_interactive(interactive, now));
}

// Emit the measurement with the next shell output, ahead of the prompt and
// before any input can be echoed. It shares the prompt's output backpressure.
fn push_main_stack_report(output: &mut Output) -> bool {
    if let Some((used, total)) = main_stack::high_water() {
        let message = LogMessage::<LOG_MESSAGE_CAPACITY>::format(format_args!(
            "Xila: main stack high-water {used} of {total} bytes (estimate)"
        ));
        if !output.push_line(message.as_bytes()) {
            return false;
        }
        output.wake_runner();
    }
    *output.port_state() = false;
    true
}

impl log::LoggerTrait for Logger {
    fn enabled(&self, level: log::Level) -> bool {
        maximum_level().enables(level)
    }

    fn write(&self, arguments: fmt::Arguments<'_>) {
        OUTPUT.log_message::<LOG_MESSAGE_CAPACITY, true>(monotonic_now(), arguments);
    }

    fn log(&self, record: &log::Record<'_>) {
        OUTPUT.log_record::<LOG_MESSAGE_CAPACITY, true>(monotonic_now(), record);
    }
}

/// Queues received bytes for the readers.
pub(crate) fn accept_input(bytes: &mut [u8]) {
    #[cfg(feature = "improv")]
    if improv::enabled() {
        improv::accept_input(bytes);
        return;
    }
    queue_terminal_input(bytes);
}

#[cfg(feature = "terminal-interrupt")]
static INTERRUPT_PENDING: embassy_sync::signal::Signal<
    embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex,
    (),
> = embassy_sync::signal::Signal::new();

fn queue_terminal_input(bytes: &[u8]) {
    #[cfg(feature = "terminal-interrupt")]
    let bytes = if let Some(rest) = INTERRUPT.defer(bytes) {
        with_input(|input| {
            input.queue.clear();
            input.readers.wake();
        });
        INTERRUPT_PENDING.signal(());
        rest
    } else {
        bytes
    };
    with_input(|input| {
        // Preserve bytes already queued and drop any new bytes that do not fit.
        // The USB consoles wait for room before they read (platforms#543).
        let accepted = input.queue.push_slice(bytes);
        if accepted < bytes.len() {
            input.record_overflow();
        } else if accepted != 0 {
            input.readers.wake();
        }
    });
}

/// Waits for queued output and moves it to `buffer`.
pub(crate) async fn next_output(buffer: &mut [u8]) -> usize {
    poll_fn(|context| OUTPUT.with(|output| output.poll_next(context, buffer))).await
}

pub(crate) fn output_is_empty() -> bool {
    OUTPUT.with(|output| output.is_empty())
}

/// Whether everything queued so far has been sent to the port.
pub fn is_output_idle() -> bool {
    OUTPUT.with(|output| output.is_idle())
}

pub(crate) fn finish_transmission() {
    OUTPUT.with(Output::finish_transmission);
}

#[cfg(any(
    feature = "esp32c3",
    feature = "esp32c5",
    feature = "esp32c6",
    feature = "esp32c61",
    feature = "esp32h2",
    feature = "esp32p4",
    feature = "esp32s3",
    feature = "esp32s31",
))]
mod usb_serial_jtag {
    use core::{future::poll_fn, task::Poll};

    use embassy_sync::waitqueue::AtomicWaker;
    use embedded_io_async::Write;
    use esp_hal::{
        Async,
        usb::usb_serial_jtag::{UsbSerialJtagRx, UsbSerialJtagTx},
    };

    use super::{
        TRANSFER_SIZE, accept_input, finish_transmission, next_output, output_is_empty, with_input,
    };

    /// The USB receive loop, while the input queue has no room for a packet.
    pub(super) static RECEIVER: AtomicWaker = AtomicWaker::new();

    /// Waits until the input queue has room for one packet. A USB receive loop
    /// that does not read makes the host wait, so no byte is lost.
    pub(crate) async fn wait_for_input_room() {
        let room = poll_fn(|context| {
            RECEIVER.register(context.waker());
            // Improv frames must arrive also while nothing reads the console.
            #[cfg(feature = "improv")]
            if super::improv::enabled() {
                return Poll::Ready(());
            }
            if with_input(|input| input.queue.available_space()) >= TRANSFER_SIZE {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        });
        #[cfg(not(feature = "terminal-interrupt"))]
        room.await;
        // A command that does not read must still receive Control+C: then read
        // and drop what does not fit.
        #[cfg(feature = "terminal-interrupt")]
        {
            let mut room = core::pin::pin!(room);
            let limit = embassy_time::Duration::from_millis(200);
            while embassy_time::with_timeout(limit, room.as_mut())
                .await
                .is_err()
                && !super::INTERRUPT.active()
            {}
        }
    }

    pub(super) async fn receive_bytes(mut receive: UsbSerialJtagRx<'static, Async>) -> ! {
        let mut buffer = [0; TRANSFER_SIZE];
        loop {
            wait_for_input_room().await;
            // Reading the controller's FIFO cannot fail.
            let count = receive.read_async(&mut buffer).await.unwrap_or(0);
            accept_input(&mut buffer[..count]);
        }
    }

    /// Without a host reading the port, a write waits until one opens it: the
    /// queued output then waits too, and the logger drops what does not fit.
    pub(super) async fn transmit_bytes(mut transmit: UsbSerialJtagTx<'static, Async>) -> ! {
        let mut buffer = [0; TRANSFER_SIZE];
        loop {
            let count = next_output(&mut buffer).await;
            // Writing to the controller's FIFO cannot fail.
            let _ = transmit.write_all(&buffer[..count]).await;
            if !output_is_empty() {
                continue;
            }
            // Send the packet now rather than when the FIFO fills.
            let _ = transmit.flush_async().await;
            finish_transmission();
        }
    }
}

#[cfg(all(feature = "usb-serial", feature = "esp32s3"))]
pub(crate) use usb_serial_jtag::wait_for_input_room;

enum Transport {
    Uart(Uart<'static, Async>),
    #[cfg(any(
        feature = "esp32c3",
        feature = "esp32c5",
        feature = "esp32c6",
        feature = "esp32c61",
        feature = "esp32h2",
        feature = "esp32p4",
        feature = "esp32s3",
        feature = "esp32s31",
    ))]
    UsbSerialJtag(esp_hal::usb::usb_serial_jtag::UsbSerialJtag<'static, Async>),
    #[cfg(all(feature = "usb-serial", feature = "esp32s3"))]
    UsbComposite(alloc::boxed::Box<crate::usb_device::UsbDeviceRunner>),
}

/// A configured console port, before the console task takes it. Unlike the
/// runner, it can be handed between contexts before the executor starts.
pub enum ConsolePort {
    /// A UART.
    Uart(Uart<'static, Blocking>),
    /// The chip's USB Serial/JTAG controller, for boards whose USB port has no
    /// USB to UART bridge.
    #[cfg(any(
        feature = "esp32c3",
        feature = "esp32c5",
        feature = "esp32c6",
        feature = "esp32c61",
        feature = "esp32h2",
        feature = "esp32p4",
        feature = "esp32s3",
        feature = "esp32s31",
    ))]
    UsbSerialJtag(esp_hal::usb::usb_serial_jtag::UsbSerialJtag<'static, Blocking>),
    /// CDC-ACM on the ESP32-S3 USB OTG controller. The device runner stays in
    /// [`crate::usb_device`] until the console task takes it.
    #[cfg(all(feature = "usb-serial", feature = "esp32s3"))]
    UsbComposite,
}

impl From<Uart<'static, Blocking>> for ConsolePort {
    fn from(serial: Uart<'static, Blocking>) -> Self {
        Self::Uart(serial)
    }
}

#[cfg(any(
    feature = "esp32c3",
    feature = "esp32c5",
    feature = "esp32c6",
    feature = "esp32c61",
    feature = "esp32h2",
    feature = "esp32p4",
    feature = "esp32s3",
    feature = "esp32s31",
))]
impl From<esp_hal::usb::usb_serial_jtag::UsbSerialJtag<'static, Blocking>> for ConsolePort {
    fn from(controller: esp_hal::usb::usb_serial_jtag::UsbSerialJtag<'static, Blocking>) -> Self {
        Self::UsbSerialJtag(controller)
    }
}

/// Owns the console port for the duration of the console task.
pub struct ConsoleRunner(Transport);

fn claim_console() {
    critical_section::with(|section| {
        assert!(
            !INITIALIZED.borrow(section).replace(true),
            "the serial console is already initialized"
        );
    });
}

impl ConsoleRunner {
    /// Takes ownership of an already configured console port: a UART, or the
    /// USB Serial/JTAG controller on the chips that have one.
    ///
    /// Call once, on the core that will run the console.
    pub fn new(port: impl Into<ConsolePort>) -> Self {
        claim_console();
        Self(match port.into() {
            ConsolePort::Uart(serial) => Transport::Uart(serial.into_async()),
            #[cfg(any(
                feature = "esp32c3",
                feature = "esp32c5",
                feature = "esp32c6",
                feature = "esp32c61",
                feature = "esp32h2",
                feature = "esp32p4",
                feature = "esp32s3",
                feature = "esp32s31",
            ))]
            ConsolePort::UsbSerialJtag(controller) => {
                Transport::UsbSerialJtag(controller.into_async())
            }
            #[cfg(all(feature = "usb-serial", feature = "esp32s3"))]
            ConsolePort::UsbComposite => Transport::UsbComposite(alloc::boxed::Box::new(
                crate::usb_device::take_runner().expect("the USB device runner was already taken"),
            )),
        })
    }

    /// Pumps input and output until the firmware stops.
    pub async fn run(self) -> ! {
        let transport = self.run_transport();
        #[cfg(feature = "terminal-interrupt")]
        let transport = async {
            // The UART waker runs in the interrupt handler. Deliver from
            // the existing console task, even while transmission waits.
            let (never, _) = embassy_futures::join::join(transport, async {
                loop {
                    INTERRUPT_PENDING.wait().await;
                    INTERRUPT.deliver();
                }
            })
            .await;
            never
        };
        #[cfg(feature = "improv")]
        {
            let (never, _) = embassy_futures::join::join(transport, improv::run()).await;
            never
        }
        #[cfg(not(feature = "improv"))]
        transport.await
    }

    async fn run_transport(self) -> ! {
        match self.0 {
            Transport::Uart(serial) => {
                let (receive, transmit) = serial.split();
                // SAFETY: `ConsoleRunner` is not `Send`, so this is the core
                // where `new` bound the UART interrupt. `receive_bytes` only
                // moves bytes to the input queue, in short steps.
                unsafe { interrupt_task::start(async move { receive_bytes(receive).await }) };
                transmit_bytes(transmit).await
            }
            #[cfg(any(
                feature = "esp32c3",
                feature = "esp32c5",
                feature = "esp32c6",
                feature = "esp32c61",
                feature = "esp32h2",
                feature = "esp32p4",
                feature = "esp32s3",
                feature = "esp32s31",
            ))]
            Transport::UsbSerialJtag(controller) => {
                let (receive, transmit) = controller.split();
                let (never, _) = embassy_futures::join::join(
                    usb_serial_jtag::receive_bytes(receive),
                    usb_serial_jtag::transmit_bytes(transmit),
                )
                .await;
                never
            }
            #[cfg(all(feature = "usb-serial", feature = "esp32s3"))]
            Transport::UsbComposite(runner) => (*runner).run().await,
        }
    }
}

/// Completes the second time that it is polled.
///
/// `select` polls its two futures at each wake. This future therefore completes
/// at the first wake after it starts.
struct AfterWakeUp {
    polled: bool,
}

impl Future for AfterWakeUp {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        if core::mem::replace(&mut self.polled, true) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

/// Reads received bytes. Starts the read again at each wake of the interrupt
/// handler, so that it arms the receive interrupts again.
///
/// The future of `read_async` in esp-hal enables its interrupts in its first
/// poll only. The interrupt handler disables each interrupt that fires, then
/// calls the waker, which polls the future in the handler. The future completes
/// only if the event is still set at that poll. The Espressif QEMU UART model
/// clears the receive timeout event when more bytes arrive. If that happens
/// between the handler's read of `int_st` and the poll, the future stays
/// pending with all of its interrupts disabled. The received bytes then stay in
/// the FIFO and nothing wakes the future.
///
/// A new `read_async` future first reads the FIFO count, then enables the
/// interrupts. A wake that finds no event therefore finds the bytes, or arms
/// the interrupts again. `read_async` is cancellation safe, so no byte is lost
/// when the read starts again.
async fn read_received(
    receive: &mut UartRx<'static, Async>,
    buffer: &mut [u8],
) -> core::result::Result<usize, RxError> {
    loop {
        match select(
            receive.read_async(&mut *buffer),
            AfterWakeUp { polled: false },
        )
        .await
        {
            Either::First(result) => return result,
            Either::Second(()) => {}
        }
    }
}

async fn receive_bytes(mut receive: UartRx<'static, Async>) -> ! {
    let mut buffer = [0; TRANSFER_SIZE];
    loop {
        match read_received(&mut receive, &mut buffer).await {
            Ok(count) => accept_input(&mut buffer[..count]),
            Err(RxError::FifoOverflowed) => with_input(InputState::record_overflow),
            Err(_) => {}
        }
    }
}

async fn transmit_bytes(mut transmit: UartTx<'static, Async>) -> ! {
    let mut buffer = [0; TRANSFER_SIZE];
    loop {
        let count = next_output(&mut buffer).await;

        let mut remaining = &buffer[..count];
        while !remaining.is_empty() {
            let written = transmit
                .write_async(remaining)
                .await
                .expect("serial write failed");
            remaining = &remaining[written..];
        }

        // Keep the transmit FIFO fed while more output is queued; wait for the
        // line to go idle only once the queue is empty.
        if !output_is_empty() {
            continue;
        }
        transmit.flush_async().await.expect("serial flush failed");

        finish_transmission();
    }
}

/// Tracks USB Serial/JTAG host traffic without enabling a frame interrupt.
/// The executor samples it between polls, including while sleep is disabled.
#[cfg(all(feature = "power-management", feature = "esp32s3"))]
pub(crate) struct UsbSerialHost {
    last_frame: esp_hal::time::Instant,
    lock: Option<task::power::SleepLock>,
}

#[cfg(all(feature = "power-management", feature = "esp32s3"))]
impl UsbSerialHost {
    pub(crate) fn new() -> Self {
        Self {
            last_frame: esp_hal::time::Instant::now(),
            lock: Some(task::power::SleepLock::acquire(
                task::power::LockClass::Console,
            )),
        }
    }

    pub(crate) fn frame_pending() -> bool {
        esp_hal::peripherals::USB_DEVICE::regs()
            .int_raw()
            .read()
            .sof()
            .bit_is_set()
    }

    pub(crate) fn update(&mut self) {
        use esp_hal::{peripherals::USB_DEVICE, time::Instant};
        use task::power::{LockClass, SleepLock};

        let registers = USB_DEVICE::regs();
        if Self::frame_pending() {
            registers
                .int_clr()
                .write(|writer| writer.sof().clear_bit_by_one());
            self.last_frame = Instant::now();
            self.lock
                .get_or_insert_with(|| SleepLock::acquire(LockClass::Console));
        } else if self.last_frame.elapsed().as_millis() >= 3 {
            self.lock = None;
        }
    }
}
