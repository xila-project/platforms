use core::time::Duration;

use io_error::{Kind, Result};

/// The size of the value of a time device.
pub const TIME_VALUE_SIZE: usize = 16;

/// Writes `time`, the time since the Unix epoch, as the value of a time device and returns its
/// size.
///
/// The value has the seconds as a `u64` at offset 0, the nanoseconds as a `u32` at offset 8 and
/// four zero bytes. The integers are little-endian. This layout does not depend on the memory
/// layout of [`Duration`].
pub fn write_time_value(time: Duration, buffer: &mut [u8]) -> Result<usize> {
    let value = buffer
        .get_mut(..TIME_VALUE_SIZE)
        .ok_or(Kind::InvalidArgument)?;
    value.fill(0);
    value[..8].copy_from_slice(&time.as_secs().to_le_bytes());
    value[8..12].copy_from_slice(&time.subsec_nanos().to_le_bytes());
    Ok(TIME_VALUE_SIZE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_value_has_a_fixed_layout() {
        let time = Duration::new(0x0102_0304_0506_0708, 0x090A_0B0C);
        let mut buffer = [0xFF; TIME_VALUE_SIZE + 1];
        assert_eq!(write_time_value(time, &mut buffer), Ok(16));
        assert_eq!(
            buffer,
            [
                8, 7, 6, 5, 4, 3, 2, 1, 0x0C, 0x0B, 0x0A, 9, 0, 0, 0, 0, 0xFF
            ]
        );
    }

    #[test]
    fn a_short_buffer_is_refused() {
        let mut buffer = [0xFF; TIME_VALUE_SIZE - 1];
        assert_eq!(
            write_time_value(Duration::ZERO, &mut buffer),
            Err(Kind::InvalidArgument)
        );
        assert_eq!(buffer, [0xFF; TIME_VALUE_SIZE - 1]);
    }
}
