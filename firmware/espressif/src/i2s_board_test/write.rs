//! The write loop of the I2S board test. It has no hardware or file system
//! access, so that `drivers/espressif/tests/i2s_board_test.rs` runs it on the
//! host. The parent module brings `Kind` into scope.

use core::time::Duration;

use super::Kind;

/// What the write loop saw, for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Waits {
    /// Writes that returned `WouldBlock`.
    pub blocked: u32,
    /// Waits for readiness.
    pub waits: u32,
    /// The longest time from a `WouldBlock` to the next accepted byte.
    pub longest: Duration,
}

/// Writes all of `buffer` with `write`. On `WouldBlock`, it calls `wait`
/// with the time that is left and writes again.
///
/// The bound does not depend on `wait`: the loop reads `now` after each
/// `WouldBlock` and returns `TimedOut` when no byte was accepted for
/// `timeout`. So a readiness probe that reports space that `write` does not
/// accept cannot make the loop run forever.
pub async fn write_all(
    mut buffer: &[u8],
    timeout: Duration,
    now: impl Fn() -> Duration,
    mut write: impl AsyncFnMut(&[u8]) -> Result<usize, Kind>,
    mut wait: impl AsyncFnMut(Duration) -> Result<(), Kind>,
    waits: &mut Waits,
) -> Result<(), Kind> {
    let mut blocked_since = None;
    while !buffer.is_empty() {
        match write(buffer).await {
            Ok(0) => return Err(Kind::WriteZero),
            Ok(written) => {
                buffer = &buffer[written..];
                if let Some(start) = blocked_since.take() {
                    waits.longest = waits.longest.max(now().saturating_sub(start));
                }
            }
            Err(Kind::WouldBlock) => {
                waits.blocked = waits.blocked.saturating_add(1);
                let start = *blocked_since.get_or_insert_with(&now);
                let elapsed = now().saturating_sub(start);
                if elapsed >= timeout {
                    return Err(Kind::TimedOut);
                }
                waits.waits = waits.waits.saturating_add(1);
                wait(timeout - elapsed).await?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
