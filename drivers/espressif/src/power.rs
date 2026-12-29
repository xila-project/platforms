use io_error::Kind;
use peripherals::power::PowerController;

#[cfg(feature = "service-guard")]
pub mod service_guard;

/// Board power controller supporting software restart.
pub struct BoardPower;

impl PowerController for BoardPower {
    fn capabilities(&self) -> u8 {
        // `device::power::Capabilities::RESTART`.
        let restart = 1 << 1;
        if cfg!(all(feature = "power-management", feature = "esp32s3")) {
            // `device::power::Capabilities::LIGHT_SLEEP`.
            restart | (1 << 3)
        } else {
            restart
        }
    }

    fn restart(&mut self, _status: u8) -> Result<(), Kind> {
        #[cfg(feature = "service-guard")]
        service_guard::clear();
        esp_hal::system::software_reset()
    }
}
