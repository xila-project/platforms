//! Single-channel ADC1 endpoints over the esp-hal one-shot driver.
//!
//! ADC2 is withheld because Wi-Fi can prevent ADC2 conversions on the ESP32,
//! ESP32-S2 and ESP32-S3. ADC1 can operate with Wi-Fi active.

mod logic;

use alloc::boxed::Box;

use esp_hal::{
    analog::adc::{Adc, AdcChannel, AdcConfig, Attenuation},
    gpio::AnalogPin,
    peripherals::ADC1,
};
use io_error::Kind;
use peripherals::adc::AdcController;

use logic::Chip;

macro_rules! select_chip {
    ($($feature:literal => $chip:ident),+ $(,)?) => {
        $(
            #[cfg(feature = $feature)]
            const CHIP: Chip = Chip::$chip;
        )+
    };
}

select_chip! {
    "esp32" => Esp32,
    "esp32c2" => Esp32C2,
    "esp32c3" => Esp32C3,
    "esp32c5" => Esp32C5,
    "esp32c6" => Esp32C6,
    "esp32c61" => Esp32C61,
    "esp32h2" => Esp32H2,
    "esp32p4" => Esp32P4,
    "esp32s2" => Esp32S2,
    "esp32s3" => Esp32S3,
    "esp32s31" => Esp32S31,
}

/// An ADC1 input. Logical channel zero selects the pin passed to [`Self::new`].
pub struct EspAdc {
    sample: Box<dyn FnMut() -> Result<u16, Kind> + Send>,
}

impl EspAdc {
    /// Configures the pin at the requested attenuation in tenths of a decibel.
    ///
    /// The ESP32-S31 has a single hardware attenuation and accepts only zero.
    pub fn new(
        adc: ADC1<'static>,
        pin: impl AnalogPin + AdcChannel + Send + 'static,
        attenuation: u8,
    ) -> Result<Self, Kind> {
        if CHIP.adc1_channel(pin.number()) != Some(pin.adc_channel()) {
            return Err(Kind::InvalidArgument);
        }

        let attenuation = to_hal_attenuation(attenuation)?;
        let mut configuration = AdcConfig::new();

        // Basic calibration uses eFuse bias data when available and keeps the
        // samples in ADC codes. Line and curve fitting return millivolts.
        #[cfg(not(any(feature = "esp32", feature = "esp32s31")))]
        let mut pin = configuration
            .enable_pin_with_cal::<_, esp_hal::analog::adc::AdcCalBasic<_>>(pin, attenuation)
            .map_err(|_| Kind::InputOutput)?;

        #[cfg(any(feature = "esp32", feature = "esp32s31"))]
        let mut pin = configuration.enable_pin(pin, attenuation);

        let mut adc = Adc::new(adc, configuration).map_err(|_| Kind::InputOutput)?;
        let sample =
            Box::new(move || nb::block!(adc.read_oneshot(&mut pin)).map_err(|_| Kind::InputOutput));
        Ok(Self { sample })
    }
}

impl AdcController for EspAdc {
    fn channel_count(&self) -> u8 {
        1
    }

    fn resolution_bits(&self) -> u8 {
        CHIP.resolution_bits()
    }

    fn reference_millivolts(&self) -> Option<u32> {
        None
    }

    fn read_raw(&mut self, channel: u8) -> Result<u16, Kind> {
        if channel != 0 {
            return Err(Kind::InvalidArgument);
        }
        (self.sample)()
    }
}

fn to_hal_attenuation(tenths_decibel: u8) -> Result<Attenuation, Kind> {
    if cfg!(feature = "esp32s31") && tenths_decibel != 0 {
        return Err(Kind::Unsupported);
    }

    const VALUES: [Attenuation; 4] = [
        Attenuation::_0dB,
        Attenuation::_2p5dB,
        Attenuation::_6dB,
        Attenuation::_11dB,
    ];
    logic::attenuation_index(tenths_decibel)
        .map(|index| VALUES[index])
        .ok_or(Kind::Unsupported)
}
