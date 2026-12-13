//! The serial console of `drivers/shared` on the RP2350: over the USB device
//! controller (feature `usb-console`) or over UART0 (feature `uart-console`).

#[cfg(any(feature = "usb-console", feature = "uart-console"))]
pub use drivers_shared::serial_console::{
    LOGGER, Logger, StandardInDevice, StandardOutDevice, host_seen,
};

#[cfg(feature = "usb-console")]
pub use usb::*;

#[cfg(feature = "usb-console")]
mod usb {
    use embassy_rp::Peri;
    use embassy_rp::peripherals::USB;
    use embassy_rp::usb::{Driver, InterruptHandler};
    use io_error::Result;

    pub use drivers_shared::serial_console::usb::UsbConsoleConfig;

    embassy_rp::bind_interrupts!(struct Irqs {
        USBCTRL_IRQ => InterruptHandler<USB>;
    });

    /// The USB driver of the RP2350.
    pub type UsbDriver = Driver<'static, USB>;

    /// The standard I/O devices and the background USB runner.
    pub type UsbConsole = drivers_shared::serial_console::usb::UsbConsole<UsbDriver>;

    /// Initialize the USB serial console (CDC-ACM).
    ///
    /// `embassy_rp::init` with its default clock configuration starts the
    /// 48 MHz USB clock from the crystal, as USB needs.
    // Keep USB setup out of the startup task to reduce firmware size.
    #[inline(never)]
    pub fn new_usb(usb: Peri<'static, USB>, config: UsbConsoleConfig) -> Result<UsbConsole> {
        UsbConsole::new(Driver::new(usb, Irqs), config)
    }
}

#[cfg(feature = "uart-console")]
pub use uart::*;

#[cfg(feature = "uart-console")]
mod uart {
    use embassy_rp::Peri;
    use embassy_rp::peripherals::UART0;
    use embassy_rp::uart::{
        BufferedInterruptHandler, BufferedUart, BufferedUartRx, BufferedUartTx, Config, RxPin,
        TxPin,
    };
    use io_error::Result;

    embassy_rp::bind_interrupts!(struct Irqs {
        UART0_IRQ => BufferedInterruptHandler<UART0>;
    });

    /// The background runner of the UART console.
    pub type UartConsoleRunner =
        drivers_shared::serial_console::uart::UartConsoleRunner<BufferedUartRx, BufferedUartTx>;

    /// Initialize the serial console on UART0 at 115,200 baud, 8 data bits,
    /// no parity and one stop bit.
    ///
    /// The driver keeps the two buffers for the life of the firmware: a few
    /// dozen bytes each are enough, because the console has its own queues.
    pub fn new_uart(
        uart: Peri<'static, UART0>,
        transmit: Peri<'static, impl TxPin<UART0>>,
        receive: Peri<'static, impl RxPin<UART0>>,
        transmit_buffer: &'static mut [u8],
        receive_buffer: &'static mut [u8],
    ) -> Result<UartConsoleRunner> {
        let uart = BufferedUart::new(
            uart,
            transmit,
            receive,
            Irqs,
            transmit_buffer,
            receive_buffer,
            Config::default(),
        );
        let (transmitter, receiver) = uart.split();
        UartConsoleRunner::new(receiver, transmitter)
    }
}
