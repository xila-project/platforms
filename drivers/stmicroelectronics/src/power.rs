//! System power device: an application reset, run by the lifecycle after it
//! committed storage. The driver cannot cut the power or sleep yet.

/// Restarts the microcontroller with a system reset.
pub struct SystemPower;

impl peripherals::power::PowerController for SystemPower {
    fn capabilities(&self) -> u8 {
        // `device::power::Capabilities::RESTART`.
        2
    }

    fn restart(&mut self, _status: u8) -> Result<(), peripherals::power::Error> {
        cortex_m::peripheral::SCB::sys_reset()
    }
}
