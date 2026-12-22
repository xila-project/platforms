use core::{
    future::{Future, poll_fn},
    marker::PhantomData,
    sync::atomic::{AtomicU8, Ordering, fence},
    task::{Context, Poll, Waker},
};

use embassy_futures::block_on;
use embassy_nrf::{
    Peri,
    buffered_uarte::{self, BufferedUarte, BufferedUarteRx},
    gpio::Pin,
    interrupt::{
        self,
        typelevel::{Binding, Handler, Interrupt},
    },
    pac::{
        self,
        uarte::{Uarte, vals},
    },
    ppi::{ConfigurableChannel, Group},
    timer::Instance as TimerInstance,
    uarte::{Baudrate, Instance},
};
use embassy_sync::waitqueue::AtomicWaker;
use embedded_io::{ErrorType, Read, Write};
use peripherals::uart::{Capabilities, Config, Error, Parity, StopBits, UartControl};

use super::super::logic::{
    UART_BAUD_RATES, UART_CAPABILITIES, UartTransmitter as Transmitter, uart_baud_rate,
    uart_transmit_interrupts, uart_transmit_service,
};

const BAUD_RATES: [Baudrate; UART_BAUD_RATES.len()] = [
    Baudrate::Baud1200,
    Baudrate::Baud2400,
    Baudrate::Baud4800,
    Baudrate::Baud9600,
    Baudrate::Baud14400,
    Baudrate::Baud19200,
    Baudrate::Baud28800,
    Baudrate::Baud31250,
    Baudrate::Baud38400,
    Baudrate::Baud56000,
    Baudrate::Baud57600,
    Baudrate::Baud76800,
    Baudrate::Baud115200,
    Baudrate::Baud230400,
    Baudrate::Baud250000,
    Baudrate::Baud460800,
    Baudrate::Baud921600,
    Baudrate::Baud1m,
];

const FRAMING_ERROR: u8 = 1;
const PARITY_ERROR: u8 = 2;

struct Events {
    receive: AtomicWaker,
    transmit: AtomicWaker,
    errors: AtomicU8,
}

impl Events {
    const fn new() -> Self {
        Self {
            receive: AtomicWaker::new(),
            transmit: AtomicWaker::new(),
            errors: AtomicU8::new(0),
        }
    }

    fn take_error(&self) -> Option<Error> {
        // Report one pending error per read. Leave the other kind pending.
        if self.errors.fetch_and(!FRAMING_ERROR, Ordering::AcqRel) & FRAMING_ERROR != 0 {
            Some(Error::Framing)
        } else if self.errors.fetch_and(!PARITY_ERROR, Ordering::AcqRel) & PARITY_ERROR != 0 {
            Some(Error::ParityError)
        } else {
            None
        }
    }
}

fn hardware<U: Instance>() -> (Uarte, &'static Events) {
    static UARTE0: Events = Events::new();
    static UARTE1: Events = Events::new();
    match U::Interrupt::IRQ {
        interrupt::UARTE1 => (pac::UARTE1, &UARTE1),
        interrupt::UARTE0 => (pac::UARTE0, &UARTE0),
        _ => unreachable!("unsupported UARTE instance"),
    }
}

/// Bind this handler before Embassy's buffered UARTE handler for the same
/// instance. Embassy services the receive DMA ring and clears line errors.
pub struct NordicUartInterrupt<U>(PhantomData<U>);

impl<U: Instance> Handler<U::Interrupt> for NordicUartInterrupt<U> {
    unsafe fn on_interrupt() {
        let (registers, events) = hardware::<U>();
        let interrupts = registers.inten().read();
        let mut errors = 0;
        let receive_error = registers.events_error().read() != 0;
        if receive_error {
            let source = registers.errorsrc().read();
            if source.framing() || source.break_() {
                errors |= FRAMING_ERROR;
            }
            if source.parity() {
                errors |= PARITY_ERROR;
            }
        }
        if errors != 0 {
            events.errors.fetch_or(errors, Ordering::Release);
        }
        if receive_error || (interrupts.rxdrdy() && registers.events_rxdrdy().read() != 0) {
            events.receive.wake();
        }

        let (finished, stopped) = uart_transmit_service(
            (interrupts.dmatxend(), interrupts.txstopped()),
            (
                registers.events_dma().tx().end().read() != 0,
                registers.events_txstopped().read() != 0,
            ),
        );
        if finished || stopped {
            registers.intenclr().write(|writer| {
                writer.set_dmatxend(finished);
                writer.set_txstopped(stopped);
            });
            events.transmit.wake();
        }
    }
}

/// EasyDMA UART. Embassy keeps the receive ring running. One transmit buffer
/// is submitted at a time so STOPTX can discard everything still queued.
pub struct NordicUart {
    receiver: BufferedUarteRx<'static>,
    registers: Uarte,
    events: &'static Events,
    transmit_buffer: &'static mut [u8],
    transmitter: Transmitter,
    configuration: Config,
    receive_capacity: usize,
    nonblocking: bool,
}

impl NordicUart {
    #[allow(
        clippy::too_many_arguments,
        reason = "The UART owns its pins, timer, channels and DMA buffers"
    )]
    pub fn new<U: Instance>(
        instance: Peri<'static, U>,
        timer: Peri<'static, impl TimerInstance>,
        start: Peri<'static, impl ConfigurableChannel>,
        count: Peri<'static, impl ConfigurableChannel>,
        group: Peri<'static, impl Group>,
        receive: Peri<'static, impl Pin>,
        transmit: Peri<'static, impl Pin>,
        interrupts: impl Binding<U::Interrupt, buffered_uarte::InterruptHandler<U>>
        + Binding<U::Interrupt, NordicUartInterrupt<U>>
        + 'static,
        receive_buffer: &'static mut [u8],
        transmit_buffer: &'static mut [u8],
    ) -> Self {
        assert!(!transmit_buffer.is_empty());
        let (registers, events) = hardware::<U>();
        let receive_capacity = receive_buffer.len();
        events.errors.store(0, Ordering::Relaxed);

        let receiver = critical_section::with(|_| {
            // Let the HAL assign both pins before it enables UARTE. Drop its
            // unused transmitter so the HAL interrupt only services the receive
            // ring. Keep the receiver alive to retain the peripheral and pins.
            let (receiver, transmitter) = BufferedUarte::new(
                instance,
                timer,
                start,
                count,
                group,
                receive,
                transmit,
                interrupts,
                embassy_nrf::uarte::Config::default(),
                receive_buffer,
                &mut [],
            )
            .split();
            drop(transmitter);
            registers
                .intenclr()
                .write(|writer| writer.set_dmatxend(true));
            receiver
        });
        Self {
            receiver,
            registers,
            events,
            transmit_buffer,
            transmitter: Transmitter::Idle,
            configuration: Config::default(),
            receive_capacity,
            nonblocking: false,
        }
    }

    fn transmitter_idle(&mut self) -> bool {
        let idle = match self.transmitter {
            Transmitter::Idle => return true,
            Transmitter::Sending => self.registers.events_dma().tx().end().read() != 0,
            Transmitter::Stopping => self.registers.events_txstopped().read() != 0,
        };
        if idle {
            fence(Ordering::Acquire);
            self.transmitter = Transmitter::Idle;
        }
        idle
    }

    fn start_transmission(&mut self, buffer: &[u8]) -> usize {
        let count = buffer
            .len()
            .min(self.transmit_buffer.len())
            .min(u16::MAX as usize);
        self.transmit_buffer[..count].copy_from_slice(&buffer[..count]);
        self.registers.events_dma().tx().end().write_value(0);
        self.registers
            .dma()
            .tx()
            .ptr()
            .write_value(self.transmit_buffer.as_ptr() as u32);
        self.registers
            .dma()
            .tx()
            .maxcnt()
            .write(|writer| writer.set_maxcnt(count as _));
        self.transmitter = Transmitter::Sending;
        fence(Ordering::Release);
        self.registers.tasks_dma().tx().start().write_value(1);
        count
    }

    fn arm_transmit_interrupts(&self) {
        let (finished, stopped) = uart_transmit_interrupts(self.transmitter);
        self.registers.intenset().write(|writer| {
            writer.set_dmatxend(finished);
            writer.set_txstopped(stopped);
        });
    }

    fn stop_transmission(&mut self) {
        self.registers.events_txstopped().write_value(0);
        self.transmitter = Transmitter::Stopping;
        // A task that waits for the DMA end of the aborted transfer needs the
        // TXSTOPPED interrupt too, because the stop produces no DMA end.
        self.arm_transmit_interrupts();
        self.registers.tasks_dma().tx().stop().write_value(1);
    }

    fn try_receive(&mut self, buffer: &mut [u8]) -> Poll<Result<usize, Error>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        if let Some(error) = self.events.take_error() {
            return Poll::Ready(Err(error));
        }
        poll_once(self.receiver.read(buffer)).map_err(map_error)
    }
}

impl Drop for NordicUart {
    fn drop(&mut self) {
        self.cancel_read();
        // Stop EasyDMA before the receiver drops and disables the peripheral.
        if self.transmitter != Transmitter::Stopping {
            self.stop_transmission();
        }
        // Detach the waker and disable the interrupts that the stop armed.
        self.cancel_transmit();
        while !self.transmitter_idle() {
            core::hint::spin_loop();
        }
    }
}

impl ErrorType for NordicUart {
    type Error = Error;
}

impl Read for NordicUart {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if self.nonblocking {
            immediate(self.try_receive(buffer))
        } else {
            block_on(poll_fn(|context| self.poll_read(context, buffer)))
        }
    }
}

impl Write for NordicUart {
    fn write(&mut self, buffer: &[u8]) -> Result<usize, Error> {
        if self.nonblocking {
            immediate(poll_once(poll_fn(|context| {
                self.poll_write(context, buffer)
            })))
        } else {
            block_on(poll_fn(|context| self.poll_write(context, buffer)))
        }
    }

    fn flush(&mut self) -> Result<(), Error> {
        block_on(poll_fn(|context| self.poll_drain(context)))
    }
}

impl UartControl for NordicUart {
    fn poll_read(
        &mut self,
        context: &mut Context<'_>,
        buffer: &mut [u8],
    ) -> Poll<Result<usize, Error>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        self.events.receive.register(context.waker());
        // The receive driver arms RXDRDY when its ring is empty. The outer
        // interrupt handler wakes this task after a byte or line error.
        self.try_receive(buffer)
    }

    fn poll_write(
        &mut self,
        context: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<Result<usize, Error>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        if self.poll_drain(context)?.is_pending() {
            return Poll::Pending;
        }
        Poll::Ready(Ok(self.start_transmission(buffer)))
    }

    fn poll_drain(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Error>> {
        if self.transmitter_idle() {
            return Poll::Ready(Ok(()));
        }
        self.events.transmit.register(context.waker());
        self.arm_transmit_interrupts();
        if self.transmitter_idle() {
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    }

    fn cancel_read(&mut self) {
        self.registers
            .intenclr()
            .write(|writer| writer.set_rxdrdy(true));
        self.events.receive.register(Waker::noop());
    }

    fn cancel_transmit(&mut self) {
        self.registers.intenclr().write(|writer| {
            writer.set_dmatxend(true);
            writer.set_txstopped(true);
        });
        self.events.transmit.register(Waker::noop());
    }

    fn capabilities(&self) -> Capabilities {
        UART_CAPABILITIES
    }

    fn config(&self) -> Config {
        self.configuration
    }

    fn configure(&mut self, configuration: Config) -> Result<(), Error> {
        let baud_rate = uart_baud_rate(&configuration)?;
        if configuration == self.configuration {
            return Ok(());
        }
        if !self.transmitter_idle() {
            return Err(Error::WouldBlock);
        }

        let parity = match configuration.parity {
            Parity::None => vals::ConfigParity::Excluded,
            Parity::Even => vals::ConfigParity::Included,
            Parity::Odd => return Err(Error::UnsupportedParity),
        };
        let stop_bits = match configuration.stop_bits {
            StopBits::One => vals::Stop::One,
            StopBits::Two => vals::Stop::Two,
        };
        self.registers.config().modify(|writer| {
            writer.set_parity(parity);
            writer.set_stop(stop_bits);
        });
        self.registers
            .baudrate()
            .write(|writer| writer.set_baudrate(BAUD_RATES[baud_rate]));
        self.configuration = configuration;
        Ok(())
    }

    fn is_nonblocking(&self) -> bool {
        self.nonblocking
    }

    fn set_nonblocking(&mut self, nonblocking: bool) -> Result<(), Error> {
        self.nonblocking = nonblocking;
        Ok(())
    }

    fn flush_rx(&mut self) -> Result<(), Error> {
        self.events.errors.store(0, Ordering::Release);
        let mut remaining = self.receive_capacity;
        // Limit the work to one ring even if the peer keeps sending.
        for _ in 0..=self.receive_capacity {
            match poll_once(self.receiver.fill_buf()) {
                Poll::Pending => break,
                Poll::Ready(Err(buffered_uarte::Error::Overrun)) => continue,
                Poll::Ready(Err(error)) => return Err(map_error(error)),
                Poll::Ready(Ok(buffer)) => {
                    let count = buffer.len().min(remaining);
                    self.receiver.consume(count);
                    remaining -= count;
                    if remaining == 0 {
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    fn flush_tx(&mut self) -> Result<(), Error> {
        if !self.transmitter_idle() && self.transmitter == Transmitter::Sending {
            self.stop_transmission();
        }
        Ok(())
    }
}

fn immediate<T>(result: Poll<Result<T, Error>>) -> Result<T, Error> {
    match result {
        Poll::Ready(result) => result,
        Poll::Pending => Err(Error::WouldBlock),
    }
}

fn poll_once<F: Future>(future: F) -> Poll<F::Output> {
    core::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop()))
}

fn map_error(error: buffered_uarte::Error) -> Error {
    match error {
        buffered_uarte::Error::Overrun => Error::Overrun,
        _ => Error::Io,
    }
}
