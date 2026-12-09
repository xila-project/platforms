#[cfg(feature = "esp32")]
use esp_hal::peripherals::I2S0;
use esp_hal::{
    peripherals::{ADC1, RNG},
    rng::{Trng, TrngSource},
};
use io_error::Kind;
use static_cell::StaticCell;

use super::RandomDevice;

static ENTROPY_SOURCE: StaticCell<TrngSource<'static>> = StaticCell::new();

impl RandomDevice {
    /// Enables the analog entropy source for the lifetime of the firmware.
    ///
    /// Call once at startup. The random number generator and analog-to-digital
    /// converter remain reserved even if the character device is unmounted.
    /// The ESP32 also reserves I2S0, which runs the converter.
    pub fn new(
        random: RNG<'static>,
        converter: ADC1<'static>,
        #[cfg(feature = "esp32")] i2s: I2S0<'static>,
    ) -> Self {
        ENTROPY_SOURCE.init_with(|| {
            TrngSource::new(
                random,
                converter,
                #[cfg(feature = "esp32")]
                i2s,
            )
        });

        Self::from_entropy_source(|buffer| {
            let random = Trng::try_new().map_err(|_| Kind::DeviceUnavailable)?;
            random.read(buffer);
            Ok(())
        })
    }
}
