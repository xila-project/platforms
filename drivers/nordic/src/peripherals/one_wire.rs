//! UARTE0 transport for the Core 1-Wire UART backend on nRF52840.
//!
//! Connect the receive pin and the open-drain transmit pin to the same bus.
//! Use an external pull-up to hold the bus high when no device drives it low.

use core::{
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
};

use embassy_futures::{block_on, join::join};
use embassy_nrf::{
    Peri, bind_interrupts,
    gpio::{Pin, Port},
    pac,
    peripherals::UARTE0,
    uarte::{Baudrate, Config, Error as UarteError, InterruptHandler, Uarte},
};
use embassy_time::{Duration, Instant};
use embedded_io::{ErrorKind, ErrorType, Read, Write};
use io_error::Kind;
use peripherals::one_wire::UartPort;

bind_interrupts!(struct Interrupts {
    UARTE0 => InterruptHandler<UARTE0>;
});

const TIMEOUT: Duration = Duration::from_millis(5);

pub struct NordicOneWirePort<'peripheral>(Uarte<'peripheral>);

impl<'peripheral> NordicOneWirePort<'peripheral> {
    pub fn new(
        peripheral: Peri<'peripheral, UARTE0>,
        receive: Peri<'peripheral, impl Pin>,
        transmit: Peri<'peripheral, impl Pin>,
    ) -> Self {
        let gpio = match transmit.port() {
            Port::Port0 => pac::P0,
            Port::Port1 => pac::P1,
        };
        let transmit_pin = transmit.pin() as usize;
        let uart = Uarte::new(peripheral, receive, transmit, Interrupts, Config::default());

        // The HAL starts TX high and leaves the transmitter idle. Disconnect
        // the high-side driver before any transfer so only the pull-up can
        // drive the bus high.
        gpio.pin_cnf(transmit_pin)
            .modify(|configuration| configuration.set_drive(pac::gpio::vals::Drive::S0d1));
        Self(uart)
    }
}

impl ErrorType for NordicOneWirePort<'_> {
    type Error = ErrorKind;
}

impl Read for NordicOneWirePort<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, ErrorKind> {
        let Some(byte) = buffer.first_mut() else {
            return Ok(0);
        };
        complete_transfer(self.0.read(core::slice::from_mut(byte)))?;
        Ok(1)
    }
}

impl Write for NordicOneWirePort<'_> {
    fn write(&mut self, buffer: &[u8]) -> Result<usize, ErrorKind> {
        let Some(&byte) = buffer.first() else {
            return Ok(0);
        };
        let buffer = [byte];
        complete_transfer(self.0.write_from_ram(&buffer))?;
        Ok(1)
    }

    fn flush(&mut self) -> Result<(), ErrorKind> {
        Ok(())
    }
}

impl UartPort for NordicOneWirePort<'_> {
    fn set_baud_rate(&mut self, baud_rate: u32) -> Result<(), ErrorKind> {
        let baud_rate = match baud_rate {
            9_600 => Baudrate::Baud9600,
            115_200 => Baudrate::Baud115200,
            _ => return Err(ErrorKind::InvalidInput),
        };
        let (_, receive) = self.0.split_by_ref();
        complete(receive.stop_rx())?;
        // EasyDMA needs space for more than the four bytes in the RX FIFO.
        complete_transfer(receive.flush_rx(&mut [0; 5]))?;

        // This driver owns UARTE0. The transmit operation has finished and
        // the receiver is stopped, so the baud rate can change here.
        let errors = pac::UARTE0.errorsrc();
        errors.write_value(errors.read());
        pac::UARTE0
            .baudrate()
            .write(|register| register.set_baudrate(baud_rate));
        Ok(())
    }

    fn exchange(&mut self, byte: u8) -> Result<u8, Kind> {
        let (transmit, receive) = self.0.split_by_ref();
        let transmitted = [byte];
        let mut received = [0];
        let send = async {
            // Wait for EasyDMA to arm the receiver before starting the slot.
            poll_fn(|_| {
                if pac::UARTE0.events_dma().rx().ready().read() == 0 {
                    Poll::Pending
                } else {
                    Poll::Ready(())
                }
            })
            .await;
            transmit.write_from_ram(&transmitted).await
        };
        let (receive_result, transmit_result) =
            complete(join(receive.read(&mut received), send)).map_err(|_| Kind::TimedOut)?;
        receive_result.map_err(|_| Kind::InputOutput)?;
        transmit_result.map_err(|_| Kind::InputOutput)?;
        Ok(received[0])
    }
}

fn complete_transfer<T>(
    transfer: impl Future<Output = Result<T, UarteError>>,
) -> Result<T, ErrorKind> {
    complete(transfer)?.map_err(|_| ErrorKind::Other)
}

fn complete<T>(transfer: impl Future<Output = T>) -> Result<T, ErrorKind> {
    let deadline = Instant::now() + TIMEOUT;
    let mut transfer = pin!(transfer);
    // This synchronous contract polls without a task waker. Use the clock
    // directly so the deadline does not need an executor timer queue entry.
    block_on(poll_fn(|context| {
        if let Poll::Ready(result) = transfer.as_mut().poll(context) {
            Poll::Ready(Ok(result))
        } else if Instant::now() >= deadline {
            Poll::Ready(Err(ErrorKind::TimedOut))
        } else {
            Poll::Pending
        }
    }))
}
