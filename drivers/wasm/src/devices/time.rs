use core::time::Duration;
use drivers_shared::devices::write_time_value;
use file_system::{DirectBaseOperations, DirectCharacterDevice, MountOperations, Size};
use io_error::{Kind, Result};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    /// JavaScript Date.now() - returns milliseconds since UNIX epoch
    #[wasm_bindgen(js_namespace = Date, js_name = now)]
    fn date_now() -> f64;
}

/// WASM Time Device
///
/// Provides access to current time information in WASM environments.
/// Uses JavaScript's Date.now() API to get the current time since UNIX epoch.
///
/// [`write_time_value`] gives the layout of the value, as in the native implementation.
pub struct TimeDevice;

impl Default for TimeDevice {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeDevice {
    pub fn new() -> Self {
        Self {}
    }

    /// Get current time as Duration since UNIX epoch
    ///
    /// Uses JavaScript's Date.now() which returns milliseconds since UNIX epoch.
    /// Converts to seconds and nanoseconds for compatibility with Duration.
    fn get_current_time() -> Result<Duration> {
        // Get milliseconds since UNIX epoch from JavaScript Date.now()
        let millis = date_now();

        // Validate that we got a valid timestamp
        if !millis.is_finite() || millis < 0.0 {
            return Err(Kind::InputOutput);
        }

        // Convert to seconds and nanoseconds
        let secs = (millis / 1000.0) as u64;
        let nanos = ((millis % 1000.0) * 1_000_000.0) as u32;

        Ok(Duration::new(secs, nanos))
    }
}

impl DirectBaseOperations for TimeDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| write_time_value(Self::get_current_time()?, buffer))
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        _: &[u8],
        _: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| Err(Kind::Unsupported))
    }
}

impl MountOperations for TimeDevice {}

impl DirectCharacterDevice for TimeDevice {}

/// Bootstrap epoch source. Browser time is untrusted for security decisions.
impl time::RealtimeSource for TimeDevice {
    fn read(&self) -> time::Result<time::RealtimeSample> {
        let millis = date_now();
        // JavaScript Date's specified range, including pre-epoch values.
        if !millis.is_finite() || millis.abs() > 8_640_000_000_000_000.0 {
            return Err(time::Error::DeviceError(Kind::InputOutput));
        }
        let millis = millis as i64;
        let seconds = millis.div_euclid(1_000);
        let nanoseconds = millis.rem_euclid(1_000) as u32 * 1_000_000;
        Ok(time::RealtimeSample {
            timestamp: time::Timestamp::new(seconds, nanoseconds)?,
            source: time::ClockSource::Host,
            resolution: Duration::from_millis(1),
            accuracy: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use drivers_shared::devices::TIME_VALUE_SIZE;
    use file_system::DirectSynchronousOperations;

    #[test]
    fn test_time_device_read() {
        let device = TimeDevice::new();
        let mut buffer = [0u8; TIME_VALUE_SIZE];

        let result = device.read_sync(&mut buffer, 0);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), TIME_VALUE_SIZE);
    }

    #[test]
    fn test_time_device_write_unsupported() {
        let device = TimeDevice::new();
        let buffer = [0u8; 8];

        let result = device.write_sync(&buffer, 0);
        assert!(matches!(result, Err(Kind::Unsupported)));
    }
}
