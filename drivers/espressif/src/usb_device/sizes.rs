//! Buffer sizes of the USB device on the USB OTG controller.
//!
//! This file has no dependency, so `tests/human_interface.rs` includes it to
//! build the device on a fake controller with the same sizes.

/// Maximum packet size of the bulk and interrupt endpoints, in bytes (full speed).
pub const ENDPOINT_MAX_PACKET_SIZE: usize = 64;

/// Buffer for the received OUT packets of the CDC-ACM console. Every OUT
/// endpoint takes its maximum packet size from it, including the control
/// endpoint 0 OUT that the driver allocates: endpoint 0 and the CDC-ACM bulk
/// endpoint, so two packets.
pub const SERIAL_OUT_BUFFER_SIZE: usize = 2 * ENDPOINT_MAX_PACKET_SIZE;

/// The same buffer with the human interface class: one more interrupt OUT
/// endpoint, so three packets.
pub const COMPOSITE_OUT_BUFFER_SIZE: usize = 3 * ENDPOINT_MAX_PACKET_SIZE;

/// Configuration descriptor of the CDC-ACM console.
pub const SERIAL_CONFIGURATION_DESCRIPTOR_SIZE: usize = 128;

/// Configuration descriptor with the human interface class.
pub const COMPOSITE_CONFIGURATION_DESCRIPTOR_SIZE: usize = 256;

/// Control buffer of the CDC-ACM console. The largest control request is the
/// line coding (7 bytes). The buffer also builds the string descriptors, which
/// it cuts when they are longer.
pub const SERIAL_CONTROL_BUFFER_SIZE: usize = 64;

/// Control buffer with the human interface class. The largest control request is
/// the read of the HID report descriptor.
pub const COMPOSITE_CONTROL_BUFFER_SIZE: usize = 256;
