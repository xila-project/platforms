/// Whole microseconds that contain at least `cycles` cycles of a clock of
/// `megahertz`.
///
/// The result has one microsecond more than the time of the cycles, because
/// the timer rounds down.
pub const fn microseconds(cycles: u64, megahertz: u64) -> u64 {
    cycles.div_ceil(megahertz) + 1
}
