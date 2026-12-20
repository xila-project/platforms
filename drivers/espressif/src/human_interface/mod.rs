//! Human interface emulation lower half over USB, on the ESP32-S3 (feature
//! `usb-human-interface`).
//!
//! The class adds a keyboard, a media remote, a mouse and system control toward
//! the connected computer to the USB device of [`crate::usb_device`], which also
//! carries the CDC-ACM console. [`UsbHumanInterface::new`] builds that device.
//! The console port it returns goes to the firmware's `Board`, and the controller
//! it returns implements `peripherals::human_interface::HumanInterfaceController`,
//! which the upper half mounts at `/devices/human_interface/emulation`.
//!
//! `logic` holds the transport-independent parts, the bounded report queue between
//! `send_report` and the USB runner task, the report framing (the identifier byte in
//! front of the report bytes) and the parsing of the keyboard LED output report. It
//! is host-tested by `tests/human_interface.rs`.

mod logic;

mod usb;

pub(crate) use logic::BusEvent;
pub(crate) use usb::{HidRunner, HumanInterfaceClass, apply_bus_event};
pub use usb::{UsbHumanInterface, UsbHumanInterfaceController};
