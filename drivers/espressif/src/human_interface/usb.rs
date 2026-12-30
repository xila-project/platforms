//! The human interface class of the USB device (feature `usb-human-interface`):
//! a keyboard, a media remote, a mouse and system control, as one HID interface
//! with numbered reports, next to the CDC-ACM console of [`crate::usb_device`].

use core::cell::RefCell;
use core::future::poll_fn;
use core::sync::atomic::{AtomicU8, Ordering};
use core::task::Poll;

use critical_section::Mutex;
use embassy_futures::join::join;
use embassy_futures::select::{Either, select};
use embassy_sync::waitqueue::WakerRegistration;
use embassy_usb::Builder;
use embassy_usb::class::hid::device::{
    Config as HidConfig, HidReader, HidReaderWriter, HidWriter, ReadError, RequestHandler,
    State as HidState,
};
use embassy_usb::class::hid::{HidBootProtocol, HidSubclass, ReportId};
use embassy_usb::control::OutResponse;
use esp_hal::peripherals::USB_FS;
use esp_hal::usb::otg::{UsbFsDm, UsbFsDp};
use io_error::Kind;
use peripherals::human_interface::{
    HumanInterfaceController, REPORT_DESCRIPTOR, REPORT_IDENTIFIER_CONSUMER,
    REPORT_IDENTIFIER_KEYBOARD, REPORT_IDENTIFIER_MOUSE, REPORT_IDENTIFIER_SYSTEM,
};
use peripherals::usb_device::UsbDeviceClass;

use super::logic::{
    BusEvent, ConnectionState, HID_POLL_MILLISECONDS, REPORT_QUEUE_CAPACITY, ReportDirection,
    ReportQueue, frame_report, get_report_response, led_indicators_from_control_payload,
    led_indicators_from_output_report, release_report,
};
use crate::console::ConsolePort;
use crate::usb_device::sizes::ENDPOINT_MAX_PACKET_SIZE;
use crate::usb_device::{Otg, UsbDeviceConfig};

/// The four report identifiers of [`REPORT_DESCRIPTOR`], to send the release
/// reports when the host comes back.
const REPORT_IDENTIFIERS: [u8; 4] = [
    REPORT_IDENTIFIER_KEYBOARD,
    REPORT_IDENTIFIER_CONSUMER,
    REPORT_IDENTIFIER_MOUSE,
    REPORT_IDENTIFIER_SYSTEM,
];

struct ReportState {
    queue: ReportQueue<REPORT_QUEUE_CAPACITY>,
    runner_waker: WakerRegistration,
}

static CONNECTION: Mutex<RefCell<ConnectionState>> =
    Mutex::new(RefCell::new(ConnectionState::new()));
static REPORT_QUEUE: Mutex<RefCell<ReportState>> = Mutex::new(RefCell::new(ReportState {
    queue: ReportQueue::new(),
    runner_waker: WakerRegistration::new(),
}));
/// Keyboard LED bitmask last reported by the host.
static INDICATORS: AtomicU8 = AtomicU8::new(0);

/// Runs `function` with the connection state and the report queue, under one
/// critical section. Every access takes the two in this order.
fn with_usb_state<T>(function: impl FnOnce(&mut ConnectionState, &mut ReportState) -> T) -> T {
    critical_section::with(|section| {
        let mut connection = CONNECTION.borrow(section).borrow_mut();
        let mut state = REPORT_QUEUE.borrow(section).borrow_mut();
        function(&mut connection, &mut state)
    })
}

/// Applies a USB bus event to the connection state and the report queue: every
/// event drops the queued reports, an event that disconnects also clears the LED
/// state (not a resume: the host is still there and its LED state is still
/// valid), and when the host comes back, one all-zero release report per
/// identifier is queued, so that no key stays held.
pub(crate) fn apply_bus_event(event: BusEvent) {
    with_usb_state(|connection, state| {
        let outcome = connection.apply(event);
        if outcome.invalidate {
            state.queue.clear();
        }
        if outcome.clear_indicators {
            INDICATORS.store(0, Ordering::Relaxed);
        }
        if outcome.host_returned {
            for identifier in REPORT_IDENTIFIERS {
                if let Some((bytes, length)) = release_report(identifier) {
                    // Best effort: a full queue keeps the older reports.
                    let _ = state.queue.push(identifier, &bytes[..length]);
                }
            }
        }
        state.runner_waker.wake();
    });
}

/// Answers the HID control requests that carry an output report: SET_REPORT with
/// the keyboard report identifier updates the LED bitmask, and GET_REPORT reads
/// the LED state back or answers an all-zero input report. The boot protocol
/// stays rejected, as [`REPORT_DESCRIPTOR`] does not declare it.
struct HidRequestHandler;

impl RequestHandler for HidRequestHandler {
    fn get_report(&mut self, identifier: ReportId, buffer: &mut [u8]) -> Option<usize> {
        // The descriptor uses numbered reports, so the response carries the
        // report identifier byte first: the LED byte for the keyboard output
        // report, zeros for an input report.
        let (direction, identifier) = match identifier {
            ReportId::In(identifier) => (ReportDirection::In, identifier),
            ReportId::Out(identifier) => (ReportDirection::Out, identifier),
            ReportId::Feature(identifier) => (ReportDirection::Feature, identifier),
        };
        get_report_response(
            direction,
            identifier,
            INDICATORS.load(Ordering::Relaxed),
            buffer,
        )
    }

    fn set_report(&mut self, identifier: ReportId, payload: &[u8]) -> OutResponse {
        match identifier {
            ReportId::Out(REPORT_IDENTIFIER_KEYBOARD) => {
                if let Some(indicators) =
                    led_indicators_from_control_payload(REPORT_IDENTIFIER_KEYBOARD, payload)
                {
                    INDICATORS.store(indicators, Ordering::Relaxed);
                }
                OutResponse::Accepted
            }
            _ => OutResponse::Rejected,
        }
    }
}

/// The human interface emulation controller of the composite USB device.
///
/// It only touches the shared connection state and report queue: the USB runner
/// task owns the endpoints. `send_report` queues the report and wakes the runner;
/// it fails with [`BUSY`](peripherals::human_interface::BUSY) when the queue is full,
/// so no report is dropped silently, and with [`Kind::NotConnected`] while no computer
/// is connected and listening.
pub struct UsbHumanInterfaceController;

impl UsbHumanInterfaceController {
    const fn new() -> Self {
        Self
    }
}

impl HumanInterfaceController for UsbHumanInterfaceController {
    fn send_report(&mut self, identifier: u8, report: &[u8]) -> Result<(), Kind> {
        with_usb_state(|connection, state| {
            if !connection.is_connected() {
                return Err(Kind::NotConnected);
            }
            // Busy when the queue is full: the report is not dropped silently.
            state.queue.push(identifier, report)?;
            state.runner_waker.wake();
            Ok(())
        })
    }

    fn is_connected(&self) -> bool {
        with_usb_state(|connection, _| connection.is_connected())
    }

    fn indicators(&self) -> u8 {
        INDICATORS.load(Ordering::Relaxed)
    }
}

struct HidBuffers {
    state: HidState<'static>,
    request_handler: HidRequestHandler,
}

static mut HID_BUFFERS: HidBuffers = HidBuffers {
    state: HidState::new(),
    request_handler: HidRequestHandler,
};

/// The HID interface of the human interface emulation.
pub(crate) struct HumanInterfaceClass;

impl UsbDeviceClass<'static, Otg> for HumanInterfaceClass {
    type Registered = HidRunner;

    fn register(self, builder: &mut Builder<'static, Otg>) -> HidRunner {
        // SAFETY: `crate::usb_device::start` registers the class at most once in
        // the system's lifetime, so no other reference to HID_BUFFERS exists.
        let buffers = unsafe { &mut *core::ptr::addr_of_mut!(HID_BUFFERS) };
        let (reader, writer) = HidReaderWriter::<Otg, 64, 64>::new(
            builder,
            &mut buffers.state,
            HidConfig {
                report_descriptor: REPORT_DESCRIPTOR,
                request_handler: Some(&mut buffers.request_handler),
                poll_ms: HID_POLL_MILLISECONDS,
                max_packet_size: ENDPOINT_MAX_PACKET_SIZE as u16,
                hid_subclass: HidSubclass::No,
                hid_boot_protocol: HidBootProtocol::None,
                interface_name: None,
            },
        )
        .split();
        HidRunner { reader, writer }
    }
}

/// The USB device with the CDC-ACM console and the human interface emulation.
pub struct UsbHumanInterface {
    /// The console port: the CDC-ACM interface of the device, handed to the
    /// firmware's `Board`.
    pub console: ConsolePort,
    /// The human interface controller, mounted at
    /// `/devices/human_interface/emulation` through the upper half.
    pub controller: UsbHumanInterfaceController,
}

impl UsbHumanInterface {
    /// Builds the device on the USB OTG full-speed controller.
    ///
    /// `data_plus` and `data_minus` are the USB D+ and D- pins (GPIO 20 and GPIO 19
    /// on the ESP32-S3). Call once: the USB PHY is a singleton.
    pub fn new(
        peripheral: USB_FS<'static>,
        data_plus: impl UsbFsDp + 'static,
        data_minus: impl UsbFsDm + 'static,
        config: UsbDeviceConfig,
    ) -> Result<Self, Kind> {
        crate::usb_device::start(peripheral, data_plus, data_minus, config)?;
        Ok(Self {
            console: ConsolePort::usb_composite(),
            controller: UsbHumanInterfaceController::new(),
        })
    }
}

/// Runs the HID report pump. The USB device runner runs it with the console.
pub(crate) struct HidRunner {
    reader: HidReader<'static, Otg, 64>,
    writer: HidWriter<'static, Otg, 64>,
}

impl HidRunner {
    pub(crate) async fn run(self) {
        pump_hid(self.reader, self.writer).await;
    }
}

/// Sends the queued HID reports on the interrupt IN endpoint and reads the LED
/// output report on the interrupt OUT endpoint.
async fn pump_hid(
    mut reader: HidReader<'static, Otg, 64>,
    mut writer: HidWriter<'static, Otg, 64>,
) {
    let write_future = async {
        loop {
            // Pop one report and capture the connection generation with it, in one
            // poll: no bus event can happen between the pop and the check below.
            let (generation, identifier, bytes, length) = poll_fn(|context| {
                with_usb_state(|connection, state| match state.queue.pop() {
                    Some((identifier, bytes, length)) => {
                        Poll::Ready((connection.generation(), identifier, bytes, length))
                    }
                    None => {
                        state.runner_waker.register(context.waker());
                        Poll::Pending
                    }
                })
            })
            .await;
            // Cheap guard: a bus event between the pop and now drops the report.
            if with_usb_state(|connection, _| connection.is_stale(generation)) {
                continue;
            }
            // The descriptor declares report identifiers, so the frame on the wire
            // starts with the identifier byte.
            let Some((frame, frame_length)) = frame_report(identifier, &bytes[..length]) else {
                continue;
            };
            // Race the write against a bus event. The write awaits the endpoint, and
            // a report popped before an unplug or a suspend would block there and be
            // sent after the host comes back, so the host would see a spurious tap.
            // `apply_bus_event` bumps the generation and wakes the runner waker on
            // every event, so the stale future below resolves and the pending write is
            // dropped (safe: loading the endpoint FIFO is one synchronous block). It
            // is the first select argument, so it also wins when the write and the
            // event become ready in the same poll, on the re-plug that re-enables the
            // endpoint.
            let stale = poll_fn(|context| {
                with_usb_state(|connection, state| {
                    if connection.is_stale(generation) {
                        Poll::Ready(())
                    } else {
                        state.runner_waker.register(context.waker());
                        Poll::Pending
                    }
                })
            });
            match select(stale, writer.write(&frame[..frame_length])).await {
                // A bus event happened while the write was pending: drop the report.
                Either::First(()) => continue,
                Either::Second(Err(_)) => {
                    // Second defence: the endpoint was disabled (bus reset or
                    // unconfiguration). The report is dropped, not retried; wait for
                    // the endpoint to be enabled again by a new configuration.
                    writer.ready().await;
                }
                Either::Second(Ok(())) => {}
            }
        }
    };

    let read_future = async {
        let mut report = [0u8; ENDPOINT_MAX_PACKET_SIZE];
        loop {
            match reader.read(&mut report).await {
                Ok(count) => {
                    if let Some(indicators) = led_indicators_from_output_report(&report[..count]) {
                        INDICATORS.store(indicators, Ordering::Relaxed);
                    }
                }
                Err(ReadError::Disabled) => reader.ready().await,
                Err(_) => {}
            }
        }
    };

    join(write_future, read_future).await;
}
