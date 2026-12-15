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

#[cfg(all(feature = "seeded-random", any(feature = "esp32", feature = "esp32s3")))]
impl RandomDevice {
    /// Seed once before radio startup. The borrowed converter returns to the
    /// caller only after the hardware entropy source has stopped (issue 339).
    pub fn seeded(
        random: RNG<'static>,
        mut converter: ADC1<'static>,
        #[cfg(feature = "esp32")] i2s: I2S0<'static>,
    ) -> Result<(Self, ADC1<'static>), Kind> {
        use chacha20::{
            ChaCha20Rng,
            rand_core::{Rng, SeedableRng},
        };
        use core::cell::RefCell;
        use critical_section::Mutex;
        use zeroize::Zeroizing;

        static GENERATOR: Mutex<RefCell<Option<ChaCha20Rng>>> = Mutex::new(RefCell::new(None));
        let source = TrngSource::new(
            random,
            converter.reborrow(),
            #[cfg(feature = "esp32")]
            i2s,
        );
        let mut seed = Zeroizing::new([0; 32]);
        Trng::try_new()
            .map_err(|_| Kind::DeviceUnavailable)?
            .read(&mut *seed);
        source.try_disable().map_err(|_| Kind::DeviceUnavailable)?;
        let generator = ChaCha20Rng::from_seed(*seed);
        critical_section::with(|section| GENERATOR.borrow(section).replace(Some(generator)));
        let device = Self::from_entropy_source(|buffer| {
            critical_section::with(|section| {
                GENERATOR
                    .borrow(section)
                    .borrow_mut()
                    .as_mut()
                    .ok_or(Kind::DeviceUnavailable)?
                    .fill_bytes(buffer);
                Ok(())
            })
        });
        Ok((device, converter))
    }
}
