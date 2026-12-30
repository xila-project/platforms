//! The serial console: standard input, standard output and the logger of a
//! headless board, over one transport.
//!
//! - [`usb`] (feature `usb-console`): USB CDC-ACM over an `embassy-usb` driver.
//! - [`uart`] (feature `uart-console`): a UART over `embedded-io-async`.
//!
//! The queues are static, so a firmware has one console. The first transport
//! created takes it.

#[cfg(any(feature = "usb-console", feature = "uart-console"))]
mod device;
#[cfg(feature = "serial-console-output")]
mod log_gate;
pub mod logic;
#[cfg(feature = "serial-console-output")]
pub mod output;
#[cfg(feature = "uart-console")]
pub mod uart;
#[cfg(feature = "usb-console")]
pub mod usb;

#[cfg(any(feature = "usb-console", feature = "uart-console"))]
pub use device::{LOGGER, Logger, StandardInDevice, StandardOutDevice, host_seen};
#[cfg(feature = "serial-console-output")]
pub use log_gate::{INTERACTIVE_BURST, INTERACTIVE_REFILL, LogAdmission, LogGate, LogImportance};

#[cfg(all(
    feature = "terminal-interrupt",
    any(feature = "usb-console", feature = "uart-console")
))]
pub use device::INTERRUPT;
