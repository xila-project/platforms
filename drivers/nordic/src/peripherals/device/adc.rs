use ::peripherals::adc::{AdcController, Error};
use embassy_futures::block_on;
use embassy_nrf::{
    Peri,
    interrupt::typelevel::{Binding, SAADC},
    peripherals,
    saadc::{self, Saadc},
};

use super::super::logic::{ADC_FULL_SCALE_MILLIVOLTS, ADC_RESOLUTION_BITS, adc_code};

/// One single-ended SAADC input. Construction performs hardware offset calibration.
/// The gain and reference stay fixed. Core converts the corrected raw code
/// using the nominal full scale. The HAL has no runtime configuration setter.
pub struct NordicAdc(Saadc<'static, 1>);

impl NordicAdc {
    pub async fn new(
        peripheral: Peri<'static, peripherals::SAADC>,
        interrupt: impl Binding<SAADC, saadc::InterruptHandler> + 'static,
        input: impl saadc::Input + 'static,
    ) -> Self {
        let mut configuration = saadc::Config::default();
        configuration.resolution = saadc::Resolution::_12bit;
        let mut channel = saadc::ChannelConfig::single_ended(input);
        channel.reference = saadc::Reference::Internal;
        channel.gain = saadc::Gain::Gain1_6;
        let converter = Saadc::new(peripheral, interrupt, configuration, [channel]);
        converter.calibrate().await;
        Self(converter)
    }
}

impl AdcController for NordicAdc {
    fn channel_count(&self) -> u8 {
        1
    }

    fn resolution_bits(&self) -> u8 {
        ADC_RESOLUTION_BITS
    }

    fn reference_millivolts(&self) -> Option<u32> {
        Some(ADC_FULL_SCALE_MILLIVOLTS)
    }

    fn read_raw(&mut self, channel: u8) -> Result<u16, Error> {
        if channel != 0 {
            return Err(Error::InvalidChannel);
        }

        // The Core contract is blocking. The interrupt-driven HAL completes
        // this one conversion without scheduling another executor task.
        let mut sample = [0i16];
        block_on(self.0.sample(&mut sample));
        Ok(adc_code(sample[0]))
    }
}
