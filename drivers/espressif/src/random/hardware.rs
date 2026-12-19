#[cfg(feature = "esp32p4")]
use core::cell::Cell;

#[cfg(feature = "esp32p4")]
use critical_section::Mutex;
#[cfg(feature = "esp32")]
use esp_hal::peripherals::I2S0;
#[cfg(feature = "esp32p4")]
use esp_hal::time::{Duration, Instant};
use esp_hal::{
    peripherals::{ADC1, RNG},
    rng::{Trng, TrngSource},
};
use io_error::Kind;
use static_cell::StaticCell;

use super::RandomDevice;

static ENTROPY_SOURCE: StaticCell<TrngSource<'static>> = StaticCell::new();

#[cfg(feature = "esp32p4")]
static LAST_SAMPLE: Mutex<Cell<Instant>> = Mutex::new(Cell::new(Instant::EPOCH));

#[cfg(feature = "esp32p4")]
fn read_word(random: &Trng) -> u32 {
    // esp-rs/esp-hal#5979: ESP-IDF v5.4.3 hw_random.c reports about 75 kHz
    // for byte samples. Allow four byte periods per word, rounded up to 54 us.
    // Add one tick because Instant rounds down to whole microseconds.
    const MINIMUM_INTERVAL: Duration = Duration::from_micros(54 + 1);

    loop {
        let word = critical_section::with(|section| {
            let last_sample = LAST_SAMPLE.borrow(section);
            if last_sample.get().elapsed() < MINIMUM_INTERVAL {
                return None;
            }

            let word = random.random();
            last_sample.set(Instant::now());
            Some(word)
        });

        if let Some(word) = word {
            return word;
        }
        // Leave interrupts enabled between checks.
        core::hint::spin_loop();
    }
}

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

        #[cfg(feature = "esp32p4")]
        critical_section::with(|section| LAST_SAMPLE.borrow(section).set(Instant::now()));

        Self::from_entropy_source(|buffer| {
            let random = Trng::try_new().map_err(|_| Kind::DeviceUnavailable)?;
            #[cfg(feature = "esp32p4")]
            for chunk in buffer.chunks_mut(size_of::<u32>()) {
                chunk.copy_from_slice(&read_word(&random).to_le_bytes()[..chunk.len()]);
            }
            #[cfg(not(feature = "esp32p4"))]
            random.read(buffer);
            Ok(())
        })
    }
}
