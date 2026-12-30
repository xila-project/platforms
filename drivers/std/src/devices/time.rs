use core::time::Duration;
use drivers_shared::devices::write_time_value;
use file_system::{DirectBaseOperations, DirectCharacterDevice, MountOperations, Size};
use io_error::{Kind, Result};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct TimeDevice;

impl DirectBaseOperations for TimeDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| {
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| Kind::InputOutput)?;
            write_time_value(time, buffer)
        })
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

/// Bootstrap epoch source. Host wall-clock changes require explicit resynchronization.
impl time::RealtimeSource for TimeDevice {
    fn read(&self) -> time::Result<time::RealtimeSample> {
        let now = SystemTime::now();
        let timestamp = match now.duration_since(UNIX_EPOCH) {
            Ok(duration) => time::Timestamp::try_from(duration)?,
            Err(before) => time::Timestamp::EPOCH
                .checked_sub(before.duration())
                .ok_or(time::Error::Overflow)?,
        };
        Ok(time::RealtimeSample {
            timestamp,
            source: time::ClockSource::Host,
            // Portable conservative quantization; actual host accuracy is unknown.
            resolution: Duration::from_millis(1),
            accuracy: None,
        })
    }
}
