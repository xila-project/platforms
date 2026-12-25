//! USB CDC-ACM transport of the serial console, over any `embassy-usb` driver.

use core::{convert::Infallible, pin::pin};
use embassy_futures::join::join3;
use embassy_futures::select::{Either, select};
use embassy_usb::class::cdc_acm::{CdcAcmClass, ControlChanged, Receiver, Sender, State};
use embassy_usb::driver::Driver;
use embassy_usb::{Builder, UsbDevice};
use io_error::Result;

use super::device::{
    StandardInDevice, StandardOutDevice, receive, set_host_connected, take, take_output,
    wait_for_output,
};
use super::logic::is_1200_bps_touch;

/// Configuration for the USB CDC-ACM serial console.
#[derive(Debug, Clone, Copy)]
pub struct UsbConsoleConfig {
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: Option<&'static str>,
    pub product: Option<&'static str>,
    pub serial_number: Option<&'static str>,
    /// Optional hook called when a 1200-bps touch sequence is detected (used
    /// by Arduino and Raspberry Pi boards to enter their bootloader).
    pub on_1200_bps_touch: Option<fn()>,
}

impl Default for UsbConsoleConfig {
    fn default() -> Self {
        Self {
            vendor_id: 0x1209,
            product_id: 0x0001,
            manufacturer: Some("Xila"),
            product: Some("Xila USB Serial"),
            serial_number: None,
            on_1200_bps_touch: None,
        }
    }
}

struct UsbBuffers {
    config_descriptor: [u8; 256],
    bos_descriptor: [u8; 16],
    msos_descriptor: [u8; 16],
    control: [u8; 64],
    cdc_state: State<'static>,
}

static mut USB_BUFFERS: UsbBuffers = UsbBuffers {
    config_descriptor: [0; 256],
    bos_descriptor: [0; 16],
    msos_descriptor: [0; 16],
    control: [0; 64],
    cdc_state: State::new(),
};

/// Runner task owning the USB device and CDC-ACM endpoints.
pub struct UsbConsoleRunner<D: Driver<'static>> {
    usb: UsbDevice<'static, D>,
    sender: Sender<'static, D>,
    receiver: Receiver<'static, D>,
    control: ControlChanged<'static>,
    on_1200_bps_touch: Option<fn()>,
}

impl<D: Driver<'static>> UsbConsoleRunner<D> {
    /// Run the USB device stack and pump bytes between endpoints and queues.
    ///
    /// The future borrows the fields of `self`. Moving them out would keep each
    /// field two times in the future, for its whole life.
    #[expect(
        clippy::manual_async_fn,
        reason = "an `async fn` keeps `self` two times in its future (Core #1225)"
    )]
    pub fn run(mut self) -> impl Future<Output = Infallible> {
        async move {
            let UsbConsoleRunner {
                usb,
                sender,
                receiver,
                control,
                on_1200_bps_touch,
            } = &mut self;

            let usb_fut = usb.run();

            let rx_fut = async {
                let mut packet = [0u8; 64];
                loop {
                    match receiver.read_packet(&mut packet).await {
                        Ok(n) if n > 0 => receive(&packet[..n]).await,
                        Ok(_) => {}
                        Err(_) => {
                            receiver.wait_connection().await;
                        }
                    }
                }
            };

            // Transmission and line state share one task: only the sender can read
            // the line coding, and a packet the host never reads must not hide the
            // port being closed.
            let tx_fut = async {
                let mut packet = [0u8; 64];
                loop {
                    let dtr = control.dtr();
                    set_host_connected(dtr);
                    if is_1200_bps_touch(sender.line_coding().data_rate(), dtr)
                        && let Some(hook) = *on_1200_bps_touch
                    {
                        hook();
                    }
                    if !dtr {
                        control.control_changed().await;
                        continue;
                    }

                    let (count, ends_on_full_packet) = take_output(&mut packet);

                    if count == 0 {
                        select(wait_for_output(), control.control_changed()).await;
                        continue;
                    }

                    if send(sender, control, &packet[..count]).await && ends_on_full_packet {
                        // A transfer that ends on a full packet needs an empty one
                        // for the host to deliver it.
                        send(sender, control, &[]).await;
                    }
                }
            };

            join3(usb_fut, rx_fut, tx_fut).await;
            core::future::pending().await
        }
    }
}

/// Sends one packet, giving it up if the host closes the port meanwhile.
/// Returns whether the host took it.
async fn send<D: Driver<'static>>(
    sender: &mut Sender<'static, D>,
    control: &ControlChanged<'static>,
    packet: &[u8],
) -> bool {
    let mut write = pin!(sender.write_packet(packet));
    loop {
        match select(write.as_mut(), control.control_changed()).await {
            Either::First(Ok(())) => return true,
            // The bus is not configured: the next line change says when it is.
            Either::First(Err(_)) => {
                control.control_changed().await;
                return false;
            }
            Either::Second(()) if !control.dtr() => return false,
            Either::Second(()) => {}
        }
    }
}

/// Structure containing standard I/O devices and the background USB runner.
pub struct UsbConsole<D: Driver<'static>> {
    pub stdin: StandardInDevice,
    pub stdout: StandardOutDevice,
    pub runner: UsbConsoleRunner<D>,
}

impl<D: Driver<'static>> UsbConsole<D> {
    /// Initialize the USB serial console (CDC-ACM) on `driver`.
    ///
    /// Returns [`io_error::Kind::ResourceBusy`] when a console already exists.
    pub fn new(driver: D, config: UsbConsoleConfig) -> Result<Self> {
        take()?;

        let mut usb_config = embassy_usb::Config::new(config.vendor_id, config.product_id);
        usb_config.manufacturer = config.manufacturer;
        usb_config.product = config.product;
        usb_config.serial_number = config.serial_number;
        usb_config.max_power = 100;
        usb_config.max_packet_size_0 = 64;

        // SAFETY: `take` ensures this block executes at most once in the system's lifetime.
        // No concurrent execution or repeated call can obtain another mutable reference to USB_BUFFERS.
        let buffers = unsafe { &mut *core::ptr::addr_of_mut!(USB_BUFFERS) };

        let mut builder = Builder::new(
            driver,
            usb_config,
            &mut buffers.config_descriptor,
            &mut buffers.bos_descriptor,
            &mut buffers.msos_descriptor,
            &mut buffers.control,
        );

        let class = CdcAcmClass::new(&mut builder, &mut buffers.cdc_state, 64);
        let usb = builder.build();
        let (sender, receiver, control) = class.split_with_control();

        Ok(Self {
            stdin: StandardInDevice,
            stdout: StandardOutDevice,
            runner: UsbConsoleRunner {
                usb,
                sender,
                receiver,
                control,
                on_1200_bps_touch: config.on_1200_bps_touch,
            },
        })
    }
}
