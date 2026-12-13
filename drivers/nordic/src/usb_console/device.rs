use embassy_nrf::Peri;
use embassy_nrf::peripherals::USBD;
use embassy_nrf::usb::Driver;
use embassy_nrf::usb::vbus_detect::HardwareVbusDetect;
use io_error::Result;

pub use drivers_shared::serial_console::usb::UsbConsoleConfig;
pub use drivers_shared::serial_console::{
    LOGGER, Logger, StandardInDevice, StandardOutDevice, host_seen,
};

embassy_nrf::bind_interrupts!(struct Irqs {
    USBD => embassy_nrf::usb::InterruptHandler<embassy_nrf::peripherals::USBD>;
    CLOCK_POWER => embassy_nrf::usb::vbus_detect::InterruptHandler;
});

/// The USB driver of the nRF52840.
pub type UsbDriver = Driver<'static, HardwareVbusDetect>;

/// The standard I/O devices and the background USB runner.
pub type UsbConsole = drivers_shared::serial_console::usb::UsbConsole<UsbDriver>;

/// Initialize the USB serial console (CDC-ACM) subsystem.
///
/// # Board Crate Clock Configuration Requirement
///
/// The nRF52840 USB peripheral requires the external 32 MHz high-frequency crystal oscillator (HFXO)
/// to be running for accurate USB clocking. By default, `embassy_nrf::config::Config::default()` selects
/// `HfclkSource::Internal` (the internal 64 MHz RC oscillator), which does not satisfy USB timing requirements.
///
/// The board crate **must** explicitly configure the external crystal before calling `embassy_nrf::init`:
///
/// ```rust,no_run
/// let mut config = embassy_nrf::config::Config::default();
/// config.hfclk_source = embassy_nrf::config::HfclkSource::ExternalXtal;
/// let peripherals = embassy_nrf::init(config);
/// ```
///
/// Failure to set `hfclk_source = HfclkSource::ExternalXtal` will result in the USB peripheral
/// failing to enumerate or clock packets properly on the host.
pub fn new(usbd: Peri<'static, USBD>, config: UsbConsoleConfig) -> Result<UsbConsole> {
    let vbus = HardwareVbusDetect::new(Irqs);
    UsbConsole::new(Driver::new(usbd, Irqs, vbus), config)
}
