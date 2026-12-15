//! Platform adapters that implement the portable peripheral contracts on esp-hal.

#[cfg(feature = "adc")]
pub mod adc;
// The CAN adapter uses the classic TWAI driver of esp-hal on these chips.
#[cfg(all(
    feature = "can",
    any(
        feature = "esp32",
        feature = "esp32c3",
        feature = "esp32c6",
        feature = "esp32h2",
        feature = "esp32p4",
        feature = "esp32s2",
        feature = "esp32s3",
    ),
))]
pub mod can;
#[cfg(all(feature = "dac", any(feature = "esp32", feature = "esp32s2")))]
pub mod dac;
#[cfg(feature = "i2c")]
pub mod i2c;
#[cfg(feature = "i2s")]
pub mod i2s;
#[cfg(all(
    feature = "one_wire",
    any(
        feature = "esp32",
        feature = "esp32c3",
        feature = "esp32c5",
        feature = "esp32c6",
        feature = "esp32h2",
        feature = "esp32p4",
        feature = "esp32s2",
        feature = "esp32s3",
        feature = "esp32s31",
    )
))]
pub mod one_wire;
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
