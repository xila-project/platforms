//! Single-channel ADC1 endpoints over the esp-hal one-shot driver.
//!
//! ADC2 is withheld because Wi-Fi can prevent ADC2 conversions on the ESP32,
//! ESP32-S2 and ESP32-S3. ADC1 can operate with Wi-Fi active.

mod logic;

use alloc::boxed::Box;

#[cfg(not(any(
    feature = "esp32",
    feature = "esp32c2",
    feature = "esp32s2",
    feature = "esp32s31"
)))]
use esp_hal::analog::adc::AdcCalCurve as Voltage;
#[cfg(any(feature = "esp32", feature = "esp32c2", feature = "esp32s2"))]
use esp_hal::analog::adc::AdcCalLine as Voltage;
#[cfg(not(feature = "esp32s31"))]
use esp_hal::analog::adc::AdcCalScheme;
use esp_hal::{
    analog::adc::{Adc, AdcChannel, AdcConfig, Attenuation},
    gpio::AnalogPin,
    peripherals::ADC1,
};
use peripherals::adc::{AdcController, Capabilities, Error};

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
    calibrated: bool,
    sample: Box<dyn FnMut(bool) -> Result<u16, Error> + Send>,
}

impl EspAdc {
    /// Configures the pin at the requested attenuation in tenths of a decibel.
    ///
    /// The ESP32-S31 has a single hardware attenuation and accepts only zero.
    pub fn new(
        adc: ADC1<'static>,
        pin: impl AnalogPin + AdcChannel + Send + 'static,
        attenuation: u8,
    ) -> Result<Self, Error> {
        if CHIP.adc1_channel(pin.number()) != Some(pin.adc_channel()) {
            return Err(Error::InvalidChannel);
        }

        let attenuation = to_hal_attenuation(attenuation)?;
        let mut configuration = AdcConfig::new();

        // Both voltage schemes include the channel correction. Apply exactly
        // one scheme to the uncorrected code from the same pin.
        #[cfg(not(feature = "esp32s31"))]
        let voltage =
            Voltage::<ADC1<'static>>::new_cal_with_channel(attenuation, pin.adc_channel()).ok();
        #[cfg(not(feature = "esp32s31"))]
        let calibrated = voltage.is_some();
        #[cfg(feature = "esp32s31")]
        let calibrated = false;

        #[cfg(not(any(feature = "esp32", feature = "esp32s31")))]
        let basic = esp_hal::analog::adc::AdcCalBasic::<ADC1<'static>>::new_cal_with_channel(
            attenuation,
            pin.adc_channel(),
        )
        .map_err(|_| Error::Other)?;

        let mut pin = configuration.enable_pin(pin, attenuation);
        let mut adc = Adc::new(adc, configuration).map_err(|_| Error::Other)?;
        let sample = Box::new(move |millivolts: bool| {
            if millivolts && !calibrated {
                return Err(Error::Unsupported);
            }
            let code = nb::block!(adc.read_oneshot(&mut pin)).map_err(|_| Error::Other)?;
            #[cfg(not(feature = "esp32s31"))]
            if millivolts {
                return Ok(voltage.as_ref().ok_or(Error::Unsupported)?.adc_val(code));
            }
            #[cfg(not(any(feature = "esp32", feature = "esp32s31")))]
            let code = basic.adc_val(code);
            Ok(code)
        });
        Ok(Self { calibrated, sample })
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

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            calibrated_voltage: self.calibrated,
            ..Capabilities::default()
        }
    }

    fn read_millivolts(&mut self, channel: u8) -> Result<u32, Error> {
        if channel != 0 {
            return Err(Error::InvalidChannel);
        }
        (self.sample)(true).map(u32::from)
    }

    fn read_raw(&mut self, channel: u8) -> Result<u16, Error> {
        if channel != 0 {
            return Err(Error::InvalidChannel);
        }
        (self.sample)(false)
    }
}

fn to_hal_attenuation(tenths_decibel: u8) -> Result<Attenuation, Error> {
    if cfg!(feature = "esp32s31") && tenths_decibel != 0 {
        return Err(Error::Unsupported);
    }

    const VALUES: [Attenuation; 4] = [
        Attenuation::_0dB,
        Attenuation::_2p5dB,
        Attenuation::_6dB,
        Attenuation::_11dB,
    ];
    logic::attenuation_index(tenths_decibel)
        .map(|index| VALUES[index])
        .ok_or(Error::Unsupported)
}
