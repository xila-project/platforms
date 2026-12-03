//! Platform adapters that implement the portable peripheral contracts on esp-hal.

#[cfg(feature = "adc")]
pub mod adc;
// esp-hal 1.2.2 exposes its classic TWAI driver on these chips.
#[cfg(all(
    feature = "can",
    any(
        feature = "esp32",
        feature = "esp32c3",
        feature = "esp32c6",
        feature = "esp32h2",
        feature = "esp32s2",
        feature = "esp32s3",
    ),
))]
pub mod can;
#[cfg(feature = "i2c")]
pub mod i2c;
pub mod pins;
#[cfg(all(
    feature = "pwm",
    any(
        feature = "esp32",
        feature = "esp32c2",
        feature = "esp32c3",
        feature = "esp32c6",
        feature = "esp32h2",
        feature = "esp32s2",
        feature = "esp32s3",
    )
))]
pub mod pwm;
#[cfg(feature = "spi")]
pub mod spi;
#[cfg(feature = "uart")]
pub mod uart;
