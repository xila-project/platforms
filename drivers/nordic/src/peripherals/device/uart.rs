use core::{
    future::Future,
    task::{Context, Poll, RawWaker, RawWakerVTable, Waker},
};
use embassy_futures::block_on;
use embassy_nrf::{
    buffered_uarte::{self, BufferedUarte},
    uarte::Baudrate,
};
use embassy_sync::waitqueue::AtomicWaker;
use embedded_io::{ErrorType, Read, Write};
use peripherals::uart::{Capabilities, Config, Error, UartControl};

use super::super::logic::{UART_BAUD_RATES, UART_CAPABILITIES, uart_baud_rate};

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

/// Wakers for one buffered UART. Give each UART its own instance.
pub struct NordicUartWakers {
    receive: AtomicWaker,
    transmit: AtomicWaker,
}

impl NordicUartWakers {
    pub const fn new() -> Self {
        Self {
            receive: AtomicWaker::new(),
            transmit: AtomicWaker::new(),
        }
    }
}

impl Default for NordicUartWakers {
    fn default() -> Self {
        Self::new()
    }
}

/// Buffered EasyDMA UART. The driver receives continuously and copies writes
/// into its transmit ring in RAM.
pub struct NordicUart {
    driver: BufferedUarte<'static>,
    configuration: Config,
    receive_capacity: usize,
    wakers: &'static NordicUartWakers,
    nonblocking: bool,
}

impl NordicUart {
    /// Wrap a driver configured without parity or flow control. Pass the
    /// length of the driver's receive buffer as `receive_capacity`.
    pub fn new(
        mut driver: BufferedUarte<'static>,
        receive_capacity: usize,
        wakers: &'static NordicUartWakers,
    ) -> Self {
        let configuration = Config::default();
        driver.set_baudrate(Baudrate::Baud115200);
        Self {
            driver,
            configuration,
            receive_capacity,
            wakers,
            nonblocking: false,
        }
    }

    fn transmitter_idle(&mut self) -> Result<bool, Error> {
        match poll_once(self.driver.flush()) {
            Poll::Ready(result) => result.map(|()| true).map_err(map_error),
            Poll::Pending => Ok(false),
        }
    }
}

impl Drop for NordicUart {
    fn drop(&mut self) {
        self.cancel_read();
        self.cancel_transmit();
    }
}

impl ErrorType for NordicUart {
    type Error = Error;
}

impl Read for NordicUart {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if buffer.is_empty() {
            return Ok(0);
        }

        let read = self.driver.read(buffer);
        if self.nonblocking {
            match poll_once(read) {
                Poll::Ready(result) => result.map_err(map_error),
                Poll::Pending => Err(Error::WouldBlock),
            }
        } else {
            block_on(read).map_err(map_error)
        }
    }
}

impl Write for NordicUart {
    fn write(&mut self, buffer: &[u8]) -> Result<usize, Error> {
        if buffer.is_empty() {
            return Ok(0);
        }

        if self.nonblocking {
            match self.driver.try_write(buffer).map_err(map_error)? {
                0 => Err(Error::WouldBlock),
                count => Ok(count),
            }
        } else {
            block_on(self.driver.write(buffer)).map_err(map_error)
        }
    }

    fn flush(&mut self) -> Result<(), Error> {
        block_on(self.driver.flush()).map_err(map_error)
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
        poll_registered(self.driver.read(buffer), context, &self.wakers.receive).map_err(map_error)
    }

    fn poll_write(
        &mut self,
        context: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<Result<usize, Error>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        poll_registered(self.driver.write(buffer), context, &self.wakers.transmit)
            .map_err(map_error)
    }

    fn poll_drain(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Error>> {
        poll_registered(self.driver.flush(), context, &self.wakers.transmit).map_err(map_error)
    }

    fn cancel_read(&mut self) {
        self.wakers.receive.register(Waker::noop());
    }

    fn cancel_transmit(&mut self) {
        self.wakers.transmit.register(Waker::noop());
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
        // Keep queued bytes at the speed at which they were accepted.
        if !self.transmitter_idle()? {
            return Err(Error::WouldBlock);
        }
        self.driver.set_baudrate(BAUD_RATES[baud_rate]);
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
        let (receiver, _) = self.driver.split_by_ref();
        // One ring's worth bounds the work when the peer keeps sending.
        let mut remaining = self.receive_capacity;
        // The driver clears the overrun flag when fill_buf reports it.
        for _ in 0..=self.receive_capacity {
            match poll_once(receiver.fill_buf()) {
                Poll::Pending => break,
                Poll::Ready(Err(buffered_uarte::Error::Overrun)) => continue,
                Poll::Ready(Err(error)) => return Err(map_error(error)),
                Poll::Ready(Ok(buffer)) => {
                    let count = buffer.len().min(remaining);
                    receiver.consume(count);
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
        // BufferedUarte provides a drain operation. It cannot discard queued bytes.
        if self.transmitter_idle()? {
            Ok(())
        } else {
            Err(Error::Io)
        }
    }
}

fn poll_registered<F: Future>(
    future: F,
    context: &mut Context<'_>,
    relay: &'static AtomicWaker,
) -> Poll<F::Output> {
    fn clone(data: *const ()) -> RawWaker {
        RawWaker::new(data, &TABLE)
    }

    fn wake(data: *const ()) {
        // SAFETY: data points to the static relay passed below.
        unsafe { &*data.cast::<AtomicWaker>() }.wake();
    }

    fn drop(_: *const ()) {}

    static TABLE: RawWakerVTable = RawWakerVTable::new(clone, wake, wake, drop);
    relay.register(context.waker());
    // SAFETY: the relay is shared, thread-safe, and lives for the whole program.
    let waker = unsafe { Waker::from_raw(clone(core::ptr::from_ref(relay).cast())) };
    let mut context = Context::from_waker(&waker);
    let mut future = core::pin::pin!(future);
    match future.as_mut().poll(&mut context) {
        // The driver registers after checking the ring. Check again in case
        // the interrupt completed a transfer before registration.
        Poll::Pending => future.poll(&mut context),
        ready => ready,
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
