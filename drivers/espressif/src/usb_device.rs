//! USB device on the ESP32-S3 USB OTG controller, over `embassy-usb` and the
//! OTG driver of esp-hal.
//!
//! The device always carries a CDC-ACM interface that runs the console. With the
//! `usb-human-interface` feature it also carries the human interface class. The
//! classes register on one builder through
//! [`peripherals::usb_device::UsbDeviceClass`]. The bus handler reports the
//! configured and suspended state to the status node, see [`bus_state`].
//!
//! The ESP32-S3 has one USB PHY, shared by the USB Serial/JTAG controller and the
//! USB OTG controller. While this device runs, the USB Serial/JTAG controller
//! stays unused, so the console is no longer available as `303a:1001`. To flash
//! the board again, hold the BOOT button while the board resets, or flash a
//! build without the `usb-serial` feature.

use core::sync::atomic::{AtomicBool, Ordering};

use embassy_futures::join::join;
use embassy_usb::class::cdc_acm::device::{
    CdcAcmClass, Config as CdcAcmConfig, ControlChanged, Receiver, Sender, State as CdcAcmState,
};
use embassy_usb::{Builder, Handler, UsbDevice};
use esp_hal::peripherals::USB_FS;
use esp_hal::usb::otg::embassy_usb_device::{Config as OtgConfig, Driver as OtgDriver};
use esp_hal::usb::otg::{Usb, UsbFsDm, UsbFsDp};
use io_error::Kind;
use peripherals::usb_device::{BusState, BusStateHandler, UsbDeviceClass};

use crate::console::ConsolePort;

pub(crate) mod sizes;

use sizes::{
    COMPOSITE_CONFIGURATION_DESCRIPTOR_SIZE, COMPOSITE_CONTROL_BUFFER_SIZE,
    COMPOSITE_OUT_BUFFER_SIZE, ENDPOINT_MAX_PACKET_SIZE, SERIAL_CONFIGURATION_DESCRIPTOR_SIZE,
    SERIAL_CONTROL_BUFFER_SIZE, SERIAL_OUT_BUFFER_SIZE,
};

/// The USB OTG full-speed driver type the device is built on.
pub(crate) type Otg = OtgDriver<'static>;

const HUMAN_INTERFACE: bool = cfg!(feature = "usb-human-interface");

const CONFIGURATION_DESCRIPTOR_SIZE: usize = if HUMAN_INTERFACE {
    COMPOSITE_CONFIGURATION_DESCRIPTOR_SIZE
} else {
    SERIAL_CONFIGURATION_DESCRIPTOR_SIZE
};

const CONTROL_BUFFER_SIZE: usize = if HUMAN_INTERFACE {
    COMPOSITE_CONTROL_BUFFER_SIZE
} else {
    SERIAL_CONTROL_BUFFER_SIZE
};

const OUT_BUFFER_SIZE: usize = if HUMAN_INTERFACE {
    COMPOSITE_OUT_BUFFER_SIZE
} else {
    SERIAL_OUT_BUFFER_SIZE
};

/// USB identifiers and strings of the device.
#[derive(Debug, Clone, Copy)]
pub struct UsbDeviceConfig {
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: Option<&'static str>,
    pub product: Option<&'static str>,
    pub serial_number: Option<&'static str>,
}

impl Default for UsbDeviceConfig {
    fn default() -> Self {
        Self {
            // The test identifiers of pid.codes, as the Nordic USB console uses.
            vendor_id: 0x1209,
            product_id: 0x0001,
            manufacturer: Some("Xila"),
            product: Some("Xila USB console"),
            serial_number: None,
        }
    }
}

/// Forwards the bus events to the status node and, with the human interface
/// class, to its connection state. One handler serves both, because the builder
/// holds at most three handlers and the two classes use one each.
///
/// esp-hal forces VBUSVALID, so an unplugged cable shows up as a suspend, not as
/// a power removal.
///
/// With the `power-management` feature, it also holds a sleep lock while a host
/// uses the bus: from a bus reset, configuration or resume until a suspend or a
/// power removal.
struct BusEvents {
    status: BusStateHandler<'static>,
    #[cfg(feature = "power-management")]
    sleep_lock: Option<task::power::SleepLock>,
}

impl BusEvents {
    /// Takes or releases the sleep lock. Without the `power-management`
    /// feature, it does nothing.
    #[cfg_attr(not(feature = "power-management"), allow(unused_variables))]
    fn keep_awake(&mut self, awake: bool) {
        #[cfg(feature = "power-management")]
        if awake {
            self.sleep_lock.get_or_insert_with(|| {
                task::power::SleepLock::acquire(task::power::LockClass::Console)
            });
        } else {
            self.sleep_lock = None;
        }
    }
}

impl Handler for BusEvents {
    fn enabled(&mut self, enabled: bool) {
        self.status.enabled(enabled);
        if !enabled {
            self.keep_awake(false);
            #[cfg(feature = "usb-human-interface")]
            crate::human_interface::apply_bus_event(crate::human_interface::BusEvent::PowerRemoved);
        }
    }

    fn reset(&mut self) {
        self.status.reset();
        self.keep_awake(true);
        #[cfg(feature = "usb-human-interface")]
        crate::human_interface::apply_bus_event(crate::human_interface::BusEvent::Reset);
    }

    fn configured(&mut self, configured: bool) {
        self.status.configured(configured);
        // An unconfigured device stays on a bus that the host uses.
        if configured {
            self.keep_awake(true);
        }
        #[cfg(feature = "usb-human-interface")]
        crate::human_interface::apply_bus_event(if configured {
            crate::human_interface::BusEvent::Configured
        } else {
            crate::human_interface::BusEvent::Unconfigured
        });
    }

    fn suspended(&mut self, suspended: bool) {
        self.status.suspended(suspended);
        self.keep_awake(!suspended);
        #[cfg(feature = "usb-human-interface")]
        crate::human_interface::apply_bus_event(if suspended {
            crate::human_interface::BusEvent::Suspended
        } else {
            crate::human_interface::BusEvent::Resumed
        });
    }
}

static BUS_STATE: BusState = BusState::new();

/// The bus state of the device, for the status node. esp-hal forces VBUSVALID, so
/// `ENABLED` is set as soon as the device starts, and a removed cable shows as
/// `SUSPENDED`.
pub fn bus_state() -> &'static BusState {
    &BUS_STATE
}

struct Buffers {
    configuration_descriptor: [u8; CONFIGURATION_DESCRIPTOR_SIZE],
    bos_descriptor: [u8; 16],
    msos_descriptor: [u8; 16],
    control: [u8; CONTROL_BUFFER_SIZE],
    endpoint_out: [u8; OUT_BUFFER_SIZE],
    cdc_state: CdcAcmState<'static>,
    bus_events: BusEvents,
}

static mut BUFFERS: Buffers = Buffers {
    configuration_descriptor: [0; CONFIGURATION_DESCRIPTOR_SIZE],
    bos_descriptor: [0; 16],
    msos_descriptor: [0; 16],
    control: [0; CONTROL_BUFFER_SIZE],
    endpoint_out: [0; OUT_BUFFER_SIZE],
    cdc_state: CdcAcmState::new(),
    bus_events: BusEvents {
        status: BUS_STATE.handler(),
        #[cfg(feature = "power-management")]
        sleep_lock: None,
    },
};

static INITIALIZED: AtomicBool = AtomicBool::new(false);

/// The runner of the device, stored by [`start`] and taken once by the console
/// task through [`take_runner`]. The embassy-usb types it owns are not `Send`, so
/// the runner does not travel inside `ConsolePort` (which the firmware keeps in a
/// static): it stays here until the console task takes it.
static mut RUNNER: Option<UsbDeviceRunner> = None;

/// Takes the runner that [`start`] stored. `None` when it was already taken.
pub(crate) fn take_runner() -> Option<UsbDeviceRunner> {
    // SAFETY: `start` writes the slot once (guarded by INITIALIZED) before the
    // console task starts, and the console task calls this once, so the access to
    // the slot is exclusive. `take` on the raw place moves the runner out and
    // leaves `None`, so a second call returns `None` instead of copying the value.
    unsafe { (*core::ptr::addr_of_mut!(RUNNER)).take() }
}

/// The CDC-ACM interface of the console.
struct SerialClass {
    state: &'static mut CdcAcmState<'static>,
}

impl UsbDeviceClass<'static, Otg> for SerialClass {
    type Registered = (
        Sender<'static, Otg>,
        Receiver<'static, Otg>,
        ControlChanged<'static>,
    );

    fn register(self, builder: &mut Builder<'static, Otg>) -> Self::Registered {
        // Both endpoints take the maximum packet size of the packet buffers,
        // instead of the default of `CdcAcmConfig::new()`, which takes it from
        // the device speed: the endpoints and the buffers cannot differ.
        let mut configuration = CdcAcmConfig::new();
        configuration.out_endpoint_options.max_packet_size = Some(ENDPOINT_MAX_PACKET_SIZE as u16);
        configuration.in_endpoint_options.max_packet_size = Some(ENDPOINT_MAX_PACKET_SIZE as u16);
        CdcAcmClass::new(builder, self.state, configuration).split_with_control()
    }
}

/// Builds the device on the USB OTG full-speed controller and stores its runner.
///
/// `data_plus` and `data_minus` are the USB D+ and D- pins (GPIO 20 and GPIO 19
/// on the ESP32-S3). The USB PHY is a singleton, so this fails with
/// [`Kind::ResourceBusy`] when called twice.
pub(crate) fn start(
    peripheral: USB_FS<'static>,
    data_plus: impl UsbFsDp + 'static,
    data_minus: impl UsbFsDm + 'static,
    config: UsbDeviceConfig,
) -> Result<(), Kind> {
    if INITIALIZED.swap(true, Ordering::SeqCst) {
        return Err(Kind::ResourceBusy);
    }

    let usb = Usb::new_fs(peripheral, data_plus, data_minus);
    // SAFETY: INITIALIZED ensures this block runs at most once in the system's
    // lifetime, so no other reference to BUFFERS exists.
    let buffers = unsafe { &mut *core::ptr::addr_of_mut!(BUFFERS) };
    let driver = OtgDriver::new(usb, &mut buffers.endpoint_out, OtgConfig::default());

    let mut usb_config = embassy_usb::Config::new(config.vendor_id, config.product_id);
    usb_config.manufacturer = config.manufacturer;
    usb_config.product = config.product;
    usb_config.serial_number = config.serial_number;
    usb_config.max_power = 100;
    usb_config.max_packet_size_0 = ENDPOINT_MAX_PACKET_SIZE as u8;

    let mut builder = Builder::new(
        driver,
        usb_config,
        &mut buffers.configuration_descriptor,
        &mut buffers.bos_descriptor,
        &mut buffers.msos_descriptor,
        &mut buffers.control,
    );

    let (cdc_sender, cdc_receiver, cdc_control) = SerialClass {
        state: &mut buffers.cdc_state,
    }
    .register(&mut builder);
    #[cfg(feature = "usb-human-interface")]
    let hid = crate::human_interface::HumanInterfaceClass.register(&mut builder);
    builder.handler(&mut buffers.bus_events);
    let usb_device = builder.build();

    // SAFETY: INITIALIZED ensures this runs at most once, so the slot is written
    // exactly once, before the console task takes the runner.
    unsafe {
        core::ptr::addr_of_mut!(RUNNER).write(Some(UsbDeviceRunner {
            usb: usb_device,
            cdc_sender,
            cdc_receiver,
            cdc_control,
            #[cfg(feature = "usb-human-interface")]
            hid,
        }));
    }
    Ok(())
}

/// Builds the device with the CDC-ACM console and returns the console port.
///
/// Taking the USB OTG controller disconnects the USB Serial/JTAG console of the
/// same port. See the module documentation for how to flash the board again.
/// With the `usb-human-interface` feature, build the device with
/// [`crate::human_interface::UsbHumanInterface::new`] instead.
pub fn serial_console(
    peripheral: USB_FS<'static>,
    data_plus: impl UsbFsDp + 'static,
    data_minus: impl UsbFsDm + 'static,
) -> Result<ConsolePort, Kind> {
    start(
        peripheral,
        data_plus,
        data_minus,
        UsbDeviceConfig::default(),
    )?;
    Ok(ConsolePort::UsbComposite)
}

/// Runs the device: the USB stack, the CDC-ACM console pump and, with the human
/// interface class, its report pump. The firmware's console task runs it.
pub struct UsbDeviceRunner {
    usb: UsbDevice<'static, Otg>,
    cdc_sender: Sender<'static, Otg>,
    cdc_receiver: Receiver<'static, Otg>,
    cdc_control: ControlChanged<'static>,
    #[cfg(feature = "usb-human-interface")]
    hid: crate::human_interface::HidRunner,
}

impl UsbDeviceRunner {
    /// Runs the USB device until the firmware stops.
    pub async fn run(self) -> ! {
        let Self {
            mut usb,
            cdc_sender,
            cdc_receiver,
            cdc_control,
            #[cfg(feature = "usb-human-interface")]
            hid,
        } = self;
        let usb_future = usb.run();
        let console_future = pump_console(cdc_sender, cdc_receiver, cdc_control);
        #[cfg(feature = "usb-human-interface")]
        embassy_futures::join::join3(usb_future, console_future, hid.run()).await;
        #[cfg(not(feature = "usb-human-interface"))]
        join(usb_future, console_future).await;
        loop {
            core::future::pending::<()>().await;
        }
    }
}

/// Pumps the CDC-ACM endpoints into the console's input and output queues, like the
/// USB Serial/JTAG transport of [`crate::console`] does.
async fn pump_console(
    mut sender: Sender<'static, Otg>,
    mut receiver: Receiver<'static, Otg>,
    control: ControlChanged<'static>,
) {
    let receive_future = async {
        let mut packet = [0u8; ENDPOINT_MAX_PACKET_SIZE];
        let mut last_warning = None;
        loop {
            match receiver.read_packet(&mut packet).await {
                Ok(count) if count > 0 => {
                    if crate::console::accept_input(&mut packet[..count]) {
                        crate::console::report_overflow(&mut last_warning);
                    }
                }
                Ok(_) => {}
                Err(_) => receiver.wait_connection().await,
            }
        }
    };

    let transmit_future = async {
        let mut packet = [0u8; ENDPOINT_MAX_PACKET_SIZE];
        loop {
            if !control.dtr() {
                // The host has no terminal open: keep the queued output until one
                // does, as the USB Serial/JTAG transport waits for the port too.
                control.control_changed().await;
                continue;
            }
            let count = crate::console::next_output(&mut packet).await;
            let ends_on_full_packet = count == packet.len() && crate::console::output_is_empty();
            match sender.write_packet(&packet[..count]).await {
                Ok(()) => {
                    if ends_on_full_packet {
                        // A transfer that ends on a full packet needs an empty one
                        // for the host to deliver it.
                        let _ = sender.write_packet(&[]).await;
                    }
                    if crate::console::output_is_empty() {
                        crate::console::finish_transmission();
                    }
                }
                // The bus is not configured: the packet is lost, as a failed write
                // cannot be queued again.
                Err(_) => {
                    crate::console::finish_transmission();
                    control.control_changed().await;
                }
            }
        }
    };

    join(receive_future, transmit_future).await;
}
