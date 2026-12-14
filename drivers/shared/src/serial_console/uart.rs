//! UART transport of the serial console, over any `embedded-io-async` reader
//! and writer.
//!
//! A UART has no line state: the transport treats the host as always
//! connected. Writers wait for space in the output queue, which the UART
//! empties at its baud rate whether or not a host listens.

use embassy_futures::join::join;
use embedded_io_async::{Read, Write};
use io_error::Result;

use super::device::{receive, set_host_connected, take, take_output, wait_for_output};

/// Size of one transfer between a queue and the UART.
const TRANSFER_SIZE: usize = 64;

/// Runner task that pumps bytes between the UART and the console queues.
pub struct UartConsoleRunner<R: Read, W: Write> {
    reader: R,
    writer: W,
}

impl<R: Read, W: Write> UartConsoleRunner<R, W> {
    /// Reserves the console for `reader` and `writer`.
    ///
    /// Returns [`io_error::Kind::ResourceBusy`] when a console already exists.
    pub fn new(reader: R, writer: W) -> Result<Self> {
        take()?;
        set_host_connected(true);
        Ok(Self { reader, writer })
    }

    /// Run the transfers in both directions.
    pub async fn run(self) -> ! {
        let UartConsoleRunner {
            mut reader,
            mut writer,
        } = self;

        let receiver = async {
            let mut buffer = [0u8; TRANSFER_SIZE];
            loop {
                // A framing, parity or overrun error loses the bytes of that
                // read only: keep reading.
                if let Ok(count) = reader.read(&mut buffer).await {
                    receive(&buffer[..count]).await;
                }
            }
        };

        let transmitter = async {
            let mut buffer = [0u8; TRANSFER_SIZE];
            loop {
                wait_for_output().await;
                let (count, _) = take_output(&mut buffer);
                // The UART cannot refuse bytes: an error here is a driver bug,
                // and the console drops the bytes rather than stop.
                let _ = writer.write_all(&buffer[..count]).await;
            }
        };

        join(receiver, transmitter).await;
        loop {
            core::future::pending::<()>().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serial_console::{LOGGER, StandardInDevice, StandardOutDevice};
    use core::cell::RefCell;
    use core::future::poll_fn;
    use embassy_futures::{block_on, select::select, yield_now};
    use embedded_io_async::ErrorType;
    use file_system::DirectBaseOperations;
    use log::LoggerTrait;
    use std::{rc::Rc, vec::Vec};

    /// Gives its bytes once, then nothing more.
    struct Reader(Option<&'static [u8]>);

    impl ErrorType for Reader {
        type Error = core::convert::Infallible;
    }

    impl Read for Reader {
        async fn read(&mut self, buffer: &mut [u8]) -> core::result::Result<usize, Self::Error> {
            match self.0.take() {
                Some(bytes) => {
                    buffer[..bytes.len()].copy_from_slice(bytes);
                    Ok(bytes.len())
                }
                None => core::future::pending().await,
            }
        }
    }

    /// Collects what the console sends.
    struct Writer(Rc<RefCell<Vec<u8>>>);

    impl ErrorType for Writer {
        type Error = core::convert::Infallible;
    }

    impl Write for Writer {
        async fn write(&mut self, buffer: &[u8]) -> core::result::Result<usize, Self::Error> {
            self.0.borrow_mut().extend_from_slice(buffer);
            Ok(buffer.len())
        }

        async fn flush(&mut self) -> core::result::Result<(), Self::Error> {
            Ok(())
        }
    }

    /// The only test of the console: its queues are static, so one transport
    /// takes them for the whole test process.
    #[test]
    fn uart_transport_moves_bytes_in_both_directions() {
        let sent = Rc::new(RefCell::new(Vec::new()));
        let runner = UartConsoleRunner::new(Reader(Some(b"ls\r")), Writer(sent.clone())).unwrap();
        // The console is taken: a second transport is refused.
        assert!(UartConsoleRunner::new(Reader(None), Writer(sent.clone())).is_err());

        let check = async {
            let mut input = [0u8; 8];
            let count = poll_fn(|context| StandardInDevice.read(context, &mut input, 0)).await;
            assert_eq!(&input[..count.unwrap()], b"ls\r");

            let written = poll_fn(|context| StandardOutDevice.write(context, b"prompt ", 0)).await;
            assert_eq!(written.unwrap(), 7);
            LOGGER.write(format_args!("ready"));
            yield_now().await;
            assert_eq!(sent.borrow().as_slice(), b"prompt ready\r\n");
        };
        block_on(select(runner.run(), check));
    }
}
