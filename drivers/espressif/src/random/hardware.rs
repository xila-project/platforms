use core::cell::Cell;

use critical_section::Mutex;
#[cfg(feature = "esp32")]
use esp_hal::peripherals::I2S0;
use esp_hal::{
    peripherals::{ADC1, RNG},
    rng::{Trng, TrngSource},
    time::{Duration, Instant},
};
use io_error::{Kind, Result};
use static_cell::StaticCell;

use super::RandomDevice;
use interval::microseconds;

mod interval;

static ENTROPY_SOURCE: StaticCell<TrngSource<'static>> = StaticCell::new();

static LAST_WORD: Mutex<Cell<Instant>> = Mutex::new(Cell::new(Instant::EPOCH));

/// Shortest time between two words of the generator, as in `esp_random` of
/// ESP-IDF v6.1.1 (`components/esp_hw_support/hw_random.c`).
///
/// ESP-IDF counts cycles of the peripheral bus clock (APB). The second number
/// is the frequency of this clock in megahertz. esp-hal 1.3.0 waits for 16
/// cycles on each chip (esp-rs/esp-hal#5979).
const WORD_INTERVAL: Duration = Duration::from_micros(cfg_select! {
    feature = "esp32s3" => microseconds(1_778, 80),
    feature = "esp32c6" => microseconds(160 * 16, 40),
    feature = "esp32h2" => microseconds(96 * 16, 32),
    feature = "esp32p4" => microseconds(400 * 14, 100),
    feature = "esp32c2" => microseconds(16, 40),
    _ => microseconds(16, 80),
});

/// Reads one word with the method of `esp_random` in ESP-IDF: it combines the
/// reads of the generator during the wait, the low-power timer and one last
/// read.
///
/// All callers share the time of the last read. The critical section keeps
/// [`WORD_INTERVAL`] between the last reads of two callers.
fn read_word(random: &Trng) -> u32 {
    let mut word = timer_bytes();
    loop {
        // Leave interrupts enabled between checks.
        word ^= random.random();
        let last_read = critical_section::with(|section| {
            let last_word = LAST_WORD.borrow(section);
            if last_word.get().elapsed() < WORD_INTERVAL {
                return None;
            }

            let last_read = random.random();
            last_word.set(Instant::now());
            Some(last_read)
        });

        if let Some(last_read) = last_read {
            return word ^ last_read;
        }
    }
}

/// The lowest byte of the low-power timer in each byte of a word. The timer of
/// the other chips needs a wait of 10 microseconds or more for a new value.
fn timer_bytes() -> u32 {
    cfg_select! {
        any(feature = "esp32c6", feature = "esp32h2", feature = "esp32p4") => {
            let timer = esp_hal::peripherals::RTC_TIMER::regs();
            timer.update().write(|write| write.main_timer_update().set_bit());
            u32::from_ne_bytes([timer.main_buf0_low().read().bits() as u8; 4])
        }
        _ => 0,
    }
}

/// Fills the buffer from the generator, as a read of the device does.
///
/// It gives an error before [`RandomDevice::new`].
pub fn fill(buffer: &mut [u8]) -> Result<()> {
    let random = Trng::try_new().map_err(|_| Kind::DeviceUnavailable)?;
    for chunk in buffer.chunks_mut(size_of::<u32>()) {
        chunk.copy_from_slice(&read_word(&random).to_le_bytes()[..chunk.len()]);
    }
    Ok(())
}

/// Sets the noise source as ESP-IDF v5.5 does
/// (`components/bootloader_support/src/bootloader_random_esp32s3.c`).
///
/// esp-hal 1.3.0 uses other values for these three settings.
#[cfg(feature = "esp32s3")]
fn use_settings_of_esp_idf() {
    // The register of the test inputs, on the internal analog bus.
    const BLOCK: u8 = 0x69;
    const HOST: u8 = 1;
    const REGISTER: u8 = 7;

    unsafe extern "C" {
        fn rom_i2c_writeReg_Mask(
            block: u8,
            host: u8,
            register: u8,
            most_significant_bit: u8,
            least_significant_bit: u8,
            value: u8,
        );
    }

    let control = esp_hal::peripherals::APB_SARADC::regs().ctrl2();
    control.modify(|_, write| write.timer_en().clear_bit());
    // SAFETY: the function is in the ROM of the chip, `TrngSource` turned on
    // the analog bus, and no other code uses it during the startup. The
    // interval has 12 bits.
    unsafe {
        // ENT_RTC, then DTEST_RTC.
        rom_i2c_writeReg_Mask(BLOCK, HOST, REGISTER, 3, 3, 0);
        rom_i2c_writeReg_Mask(BLOCK, HOST, REGISTER, 1, 0, 0);
        control.modify(|_, write| write.timer_target().bits(70));
    }
    control.modify(|_, write| write.timer_en().set_bit());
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
        #[cfg(feature = "esp32s3")]
        use_settings_of_esp_idf();

        critical_section::with(|section| LAST_WORD.borrow(section).set(Instant::now()));

        Self::from_entropy_source(fill)
    }
}
