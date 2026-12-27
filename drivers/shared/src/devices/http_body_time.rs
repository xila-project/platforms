//! The time limit of a complete HTTP body. The browser clients use it too.

/// Time for the body, before the time for its received bytes.
pub const BODY_TIME_SECONDS: u64 = 30;
/// Lowest average speed of a body, in bytes each second, with its framing. A
/// body at 2 KB each second is a legitimate download on a slow network, and this
/// limit is half of that speed. A complete HTTPS record of 16 KB must arrive in
/// one read of 15 seconds, which already needs more than this speed
/// (platforms#829).
const MINIMUM_BODY_SPEED: u64 = 1024;

/// The time that `received` bytes of a body add to its limit, in a clock with
/// `units_per_second`.
pub const fn body_time(received: usize, units_per_second: u64) -> u64 {
    received as u64 * units_per_second / MINIMUM_BODY_SPEED
}
