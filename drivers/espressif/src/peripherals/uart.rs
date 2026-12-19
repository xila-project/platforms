//! ESP UART endpoint with interrupt-driven device node operations.
//!
//! The endpoint uses the HAL configuration and interrupt handler. Applying a
//! new configuration resets both hardware FIFOs. `configure` therefore returns
//! `WouldBlock` until the transmitter is idle, so that no accepted byte is lost.
//!
//! `FLUSH_TX` is unavailable and returns an input/output error. The HAL resets
//! the transmit FIFO only inside `apply_config`, which also resets the receive
//! FIFO. On the ESP32, the reset of `UART1` and `UART2` cannot remove unsent
//! bytes, and the reset of `UART0` disturbs the TX line (platforms#532).
//!
//! `DRAIN` waits for an empty transmit FIFO and an idle transmitter, without a
//! timeout. With XON/XOFF flow control, a peer can hold it indefinitely.

use core::task::{Context, Poll, Waker};
use embedded_io::{ErrorType, Read, Write};
use esp_hal::{
    Blocking,
    asynch::AtomicWaker,
    gpio::interconnect::{PeripheralInput, PeripheralOutput},
    peripherals::UART0,
    uart::{
        Config as HalConfig, DataBits as HalDataBits, Instance, Parity as HalParity, RxConfig,
        RxError, StopBits as HalStopBits, SwFlowControl, Uart as HalUart,
    },
};
use peripherals::uart::{
    Capabilities, Config, DataBits, Error, FlowControl, Parity, StopBits, UartControl,
};

/// Capabilities of the ESP UART endpoint. Baud range is conservative until
/// validated on boards.
pub const CAPABILITIES: Capabilities = Capabilities {
    min_baud_rate: 300,
    max_baud_rate: 2_000_000,
    data_five: true,
    data_six: true,
    data_seven: true,
    data_eight: true,
    stop_two: true,
    parity_even: true,
    parity_odd: true,
    rts_cts: false,
    xon_xoff: true,
};

/// XON and XOFF characters used by software flow control.
const XON: u8 = 0x11;
const XOFF: u8 = 0x13;
/// Receive FIFO fill levels, in bytes, at which XON and XOFF are sent. Fixed
/// values until they can be tuned on hardware.
const XON_THRESHOLD: u8 = 20;
const XOFF_THRESHOLD: u8 = 100;

/// Owned UART endpoint.
pub struct EspUart {
    uart: HalUart<'static, Blocking>,
    registers: usize,
    receive_waker: &'static AtomicWaker,
    transmit_waker: &'static AtomicWaker,
    config: Config,
    nonblocking: bool,
}

impl EspUart {
    pub fn new(instance: impl Instance + 'static, config: Config) -> Result<Self, Error> {
        CAPABILITIES.check(&config)?;
        let (information, state) = instance.parts();
        let registers = information.register_block.expose_provenance();
        let mut uart = HalUart::new(instance, to_hal_config(&config)?).map_err(|_| Error::Io)?;
        uart.set_interrupt_handler(information.async_handler);
        Ok(Self {
            uart,
            registers,
            receive_waker: &state.rx_waker,
            transmit_waker: &state.tx_waker,
            config,
            nonblocking: false,
        })
    }

    pub fn with_rx(mut self, pin: impl PeripheralInput<'static>) -> Self {
        self.uart = self.uart.with_rx(pin);
        self
    }

    pub fn with_tx(mut self, pin: impl PeripheralOutput<'static>) -> Self {
        self.uart = self.uart.with_tx(pin);
        self
    }

    fn set_receive_interrupts(&self, enable: bool) {
        // SAFETY: the register address comes from the owned UART instance.
        // All normal UART instances use the register layout of UART0.
        let registers = unsafe { &*UART0::ptr().with_addr(self.registers) };
        critical_section::with(|_| {
            if enable {
                // Report fresh receive progress. Keep pending line errors for the read.
                registers.int_clr().write(|writer| {
                    writer
                        .rxfifo_full()
                        .clear_bit_by_one()
                        .rxfifo_tout()
                        .clear_bit_by_one()
                });
            }
            registers.int_ena().modify(|_, writer| {
                writer
                    .rxfifo_full()
                    .bit(enable)
                    .rxfifo_tout()
                    .bit(enable)
                    .rxfifo_ovf()
                    .bit(enable)
                    .frm_err()
                    .bit(enable)
                    .parity_err()
                    .bit(enable)
                    .glitch_det()
                    .bit(enable)
                    .brk_det()
                    .bit(enable)
            });
        });
    }

    fn set_transmit_interrupts(&self, space: bool, done: bool) {
        // SAFETY: the register address comes from the owned UART instance.
        let registers = unsafe { &*UART0::ptr().with_addr(self.registers) };
        critical_section::with(|_| {
            registers
                .int_clr()
                .write(|writer| writer.txfifo_empty().bit(space).tx_done().bit(done));
            registers
                .int_ena()
                .modify(|_, writer| writer.txfifo_empty().bit(space).tx_done().bit(done));
        });
    }

    fn transmit_fifo_count(&self) -> u32 {
        // SAFETY: the register address comes from the owned UART instance.
        let registers = unsafe { &*UART0::ptr().with_addr(self.registers) };
        // The field is 8 bits wide on the ESP32 and wider on other chips.
        u32::from(registers.status().read().txfifo_cnt().bits())
    }

    fn transmitter_idle(&self) -> bool {
        // SAFETY: the register address comes from the owned UART instance.
        let registers = unsafe { &*UART0::ptr().with_addr(self.registers) };
        if self.transmit_fifo_count() != 0 {
            return false;
        }
        #[cfg(feature = "esp32")]
        let state = registers.status().read().st_utx_out().bits();
        #[cfg(not(feature = "esp32"))]
        let state = registers.fsm_status().read().st_utx_out().bits();
        state == 0
    }
}

impl ErrorType for EspUart {
    type Error = Error;
}

impl Read for EspUart {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if buffer.is_empty() {
            return Ok(0);
        }
        if self.nonblocking {
            return match self.uart.read_buffered(buffer).map_err(map_rx_error)? {
                0 => Err(Error::WouldBlock),
                count => Ok(count),
            };
        }
        self.uart.read(buffer).map_err(map_rx_error)
    }
}

impl Write for EspUart {
    fn write(&mut self, buffer: &[u8]) -> Result<usize, Error> {
        if buffer.is_empty() {
            return Ok(0);
        }
        if self.nonblocking && !self.uart.write_ready() {
            return Err(Error::WouldBlock);
        }

        self.uart.write(buffer).map_err(|_| Error::Io)
    }

    fn flush(&mut self) -> Result<(), Error> {
        self.uart.flush().map_err(|_| Error::Io)
    }
}

impl UartControl for EspUart {
    fn poll_read(
        &mut self,
        context: &mut Context<'_>,
        buffer: &mut [u8],
    ) -> Poll<Result<usize, Error>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let count = self.uart.read_buffered(buffer).map_err(map_rx_error)?;
        if count != 0 {
            return Poll::Ready(Ok(count));
        }

        self.receive_waker.register(context.waker());
        self.set_receive_interrupts(true);
        match self.uart.read_buffered(buffer).map_err(map_rx_error)? {
            0 => Poll::Pending,
            count => Poll::Ready(Ok(count)),
        }
    }

    fn poll_write(
        &mut self,
        context: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<Result<usize, Error>> {
        if buffer.is_empty() {
            return Poll::Ready(Ok(0));
        }
        if !self.uart.write_ready() {
            self.transmit_waker.register(context.waker());
            self.set_transmit_interrupts(true, false);
            if !self.uart.write_ready() {
                return Poll::Pending;
            }
        }
        Poll::Ready(self.uart.write(buffer).map_err(|_| Error::Io))
    }

    fn poll_drain(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Error>> {
        if self.transmitter_idle() {
            return Poll::Ready(Ok(()));
        }
        if self.transmit_fifo_count() != 0 {
            // TX_DONE is raised when the FIFO empties. Arming clears the old
            // event, so the next event comes from the bytes that are queued now.
            self.transmit_waker.register(context.waker());
            self.set_transmit_interrupts(false, true);
            if self.transmitter_idle() {
                return Poll::Ready(Ok(()));
            }
            if self.transmit_fifo_count() != 0 {
                return Poll::Pending;
            }
        }
        // The FIFO is empty and the last frame is still in the shift register.
        // On the ESP32, TX_DONE can precede the end of that frame and no later
        // event reports it. Poll again at once. This lasts at most one frame.
        context.waker().wake_by_ref();
        Poll::Pending
    }

    fn cancel_read(&mut self) {
        self.set_receive_interrupts(false);
        self.receive_waker.register(Waker::noop());
    }

    fn cancel_transmit(&mut self) {
        self.set_transmit_interrupts(false, false);
        self.transmit_waker.register(Waker::noop());
    }

    fn capabilities(&self) -> Capabilities {
        CAPABILITIES
    }

    fn config(&self) -> Config {
        self.config
    }

    fn configure(&mut self, config: Config) -> Result<(), Error> {
        CAPABILITIES.check(&config)?;
        let hal_configuration = to_hal_config(&config)?;
        if config == self.config {
            return Ok(());
        }
        if !self.transmitter_idle() {
            // Applying a configuration resets the FIFOs and drops unsent bytes.
            return Err(Error::WouldBlock);
        }
        self.uart
            .apply_config(&hal_configuration)
            .map_err(|_| Error::Io)?;
        self.config = config;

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
        let mut scratch = [0u8; 16];
        while self.uart.read_ready() {
            // Bytes and receive errors are discarded; the FIFO is drained
            // until it reports no data.
            let _ = self.uart.read(&mut scratch);
        }

        Ok(())
    }

    fn flush_tx(&mut self) -> Result<(), Error> {
        // Discarding queued output needs a transmit FIFO reset, which esp-hal only
        // does in `apply_config` together with a receive FIFO reset. See the
        // module documentation and platforms#532. Waiting for the FIFO to drain
        // is not a substitute: with XON/XOFF the peer can stop transmission
        // indefinitely.
        Err(Error::Io)
    }
}

fn to_hal_config(config: &Config) -> Result<HalConfig, Error> {
    let data_bits = match config.data_bits {
        DataBits::Five => HalDataBits::_5,
        DataBits::Six => HalDataBits::_6,
        DataBits::Seven => HalDataBits::_7,
        DataBits::Eight => HalDataBits::_8,
    };
    let parity = match config.parity {
        Parity::None => HalParity::None,
        Parity::Even => HalParity::Even,
        Parity::Odd => HalParity::Odd,
    };
    let stop_bits = match config.stop_bits {
        StopBits::One => HalStopBits::_1,
        StopBits::Two => HalStopBits::_2,
    };
    let sw_flow_control = match config.flow_control {
        FlowControl::None => SwFlowControl::Disabled,
        FlowControl::XonXoff => SwFlowControl::Enabled {
            xon_char: XON,
            xoff_char: XOFF,
            xon_threshold: XON_THRESHOLD,
            xoff_threshold: XOFF_THRESHOLD,
        },
        FlowControl::RtsCts => return Err(Error::UnsupportedFlowControl),
    };

    Ok(HalConfig::default()
        .with_rx(RxConfig::default().with_fifo_full_threshold(1))
        .with_baudrate(config.baud_rate)
        .with_data_bits(data_bits)
        .with_parity(parity)
        .with_stop_bits(stop_bits)
        .with_sw_flow_ctrl(sw_flow_control))
}

fn map_rx_error(error: RxError) -> Error {
    match error {
        RxError::FifoOverflowed => Error::Overrun,
        RxError::FrameFormatViolated => Error::Framing,
        RxError::ParityMismatch => Error::ParityError,
        _ => Error::Io,
    }
}
