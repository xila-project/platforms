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
#[path = "generator.rs"]
mod generator;

#[cfg(all(feature = "seeded-random", any(feature = "esp32", feature = "esp32s3")))]
impl RandomDevice {
    /// Seed once before radio startup. The borrowed converter returns to the
    /// caller only after the hardware entropy source has stopped (issue 339).
    pub fn seeded(
        random: RNG<'static>,
        mut converter: ADC1<'static>,
        #[cfg(feature = "esp32")] i2s: I2S0<'static>,
    ) -> Result<(Self, ADC1<'static>), Kind> {
        use core::cell::RefCell;
        use critical_section::Mutex;
        use esp_hal::rng::Rng;
        use zeroize::Zeroizing;

        static KEY: Mutex<RefCell<[u8; 32]>> = Mutex::new(RefCell::new([0; 32]));
        let source = TrngSource::new(
            random,
            converter.reborrow(),
            #[cfg(feature = "esp32")]
            i2s,
        );
        {
            let random = Trng::try_new().map_err(|_| Kind::DeviceUnavailable)?;
            let mut key = Zeroizing::new([0; 32]);
            for _ in 0..3 {
                let mut seed = Zeroizing::new([0; 32]);
                random.read(&mut *seed);
                generator::step(&mut key, &seed, &mut []);
            }
            critical_section::with(|section| KEY.borrow_ref_mut(section).copy_from_slice(&*key));
        }
        source.try_disable().map_err(|_| Kind::DeviceUnavailable)?;
        let device = Self::from_entropy_source(|buffer| {
            // Wi-Fi can disable radio entropy during this read. Never hold a
            // Trng guard after startup. Sample outside the cross-core lock.
            let mut input = Zeroizing::new([0; 32]);
            Rng::new().read(&mut *input);
            critical_section::with(|section| {
                generator::step(&mut KEY.borrow_ref_mut(section), &input, buffer);
            });
            Ok(())
        });
        Ok((device, converter))
    }
}
