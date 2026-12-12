//! Standard-speed slot timing in microseconds, at one RMT tick per microsecond.

#[derive(Clone, Copy)]
pub(super) enum Slot {
    Reset,
    Read,
    Write(bool),
}

impl Slot {
    pub(super) const fn pulse(self) -> (u16, u16) {
        match self {
            Self::Reset => (480, 480),
            Self::Write(false) => (60, 10),
            Self::Read | Self::Write(true) => (6, 64),
        }
    }

    pub(super) const fn idle_threshold(self) -> u16 {
        match self {
            Self::Reset => 550,
            _ => 80,
        }
    }
}

/// The result of one look at a capture in progress.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CaptureStep {
    Wait,
    Finished(usize),
    Overflow,
    Expired,
}

/// Decides what to do after the receiver copied pulse codes. A full buffer is
/// an overflow, also when the receiver has ended: a slot has fewer pulses than
/// the buffer holds, so a full buffer means that the bus is not quiet.
pub(super) fn capture_step(
    count: usize,
    capacity: usize,
    done: bool,
    expired: bool,
) -> CaptureStep {
    if count >= capacity {
        CaptureStep::Overflow
    } else if done {
        CaptureStep::Finished(count)
    } else if expired {
        CaptureStep::Expired
    } else {
        CaptureStep::Wait
    }
}

// The capture can start in the idle high state. Measure from the first falling
// edge, and stop at the HAL's zero-length end marker.
fn bus_pulses(pulses: impl IntoIterator<Item = (bool, u16)>) -> impl Iterator<Item = (bool, u16)> {
    pulses
        .into_iter()
        .take_while(|&(_, duration)| duration != 0)
        .skip_while(|&(high, _)| high)
}

pub(super) fn presence(pulses: impl IntoIterator<Item = (bool, u16)>) -> Option<bool> {
    let mut pulses = bus_pulses(pulses);
    // Verify that the receiver saw the master's pulse before interpreting any
    // device response. Allow a few ticks for edge quantization and rise time.
    if !matches!(pulses.next(), Some((false, 477..=490))) {
        return None;
    }

    match (pulses.next(), pulses.next()) {
        (None | Some((true, _)), None) => Some(false),
        (Some((true, 10..=65)), Some((false, 55..=290))) => Some(true),
        _ => None,
    }
}

pub(super) fn read_slot(pulses: impl IntoIterator<Item = (bool, u16)>) -> Option<bool> {
    let mut pulses = bus_pulses(pulses);
    let (_, low) = pulses.next()?;
    // A low segment at the idle threshold indicates a bus held low.
    if !(4..Slot::Read.idle_threshold()).contains(&low) {
        return None;
    }

    let mut sample = 15;
    for (high, duration) in core::iter::once((false, low)).chain(pulses) {
        if sample < duration {
            return Some(high);
        }
        sample -= duration;
    }
    // Some RMT versions omit the trailing idle high run.
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_standard_speed_slots() {
        assert_eq!(Slot::Reset.pulse(), (480, 480));
        assert_eq!(Slot::Read.pulse(), (6, 64));
        assert_eq!(Slot::Write(true).pulse(), (6, 64));
        assert_eq!(Slot::Write(false).pulse(), (60, 10));
    }

    #[test]
    fn reports_overflow_before_any_timeout() {
        assert_eq!(capture_step(0, 6, false, false), CaptureStep::Wait);
        assert_eq!(capture_step(3, 6, true, false), CaptureStep::Finished(3));
        assert_eq!(capture_step(3, 6, false, true), CaptureStep::Expired);
        assert_eq!(capture_step(6, 6, false, false), CaptureStep::Overflow);
        assert_eq!(capture_step(6, 6, false, true), CaptureStep::Overflow);
        assert_eq!(capture_step(6, 6, true, false), CaptureStep::Overflow);
    }

    #[test]
    fn distinguishes_presence_and_bus_faults() {
        assert_eq!(
            presence([(true, 3), (false, 480), (true, 550)]),
            Some(false)
        );
        assert_eq!(presence([(false, 480), (true, 0)]), Some(false));
        assert_eq!(
            presence([(false, 480), (true, 30), (false, 120), (true, 0)]),
            Some(true),
        );
        assert_eq!(presence([(false, 550)]), None);
        assert_eq!(presence([(true, 550)]), None);
        assert_eq!(presence([(false, 480), (true, 30), (false, 550)]), None);
    }

    #[test]
    fn samples_at_fifteen_microseconds_from_the_falling_edge() {
        assert_eq!(read_slot([(true, 9), (false, 6), (true, 80)]), Some(true));
        assert_eq!(read_slot([(false, 35), (true, 80)]), Some(false));
        assert_eq!(read_slot([(false, 6), (true, 4), (false, 35)]), Some(false));
        assert_eq!(read_slot([(false, 6), (true, 0)]), Some(true));
        assert_eq!(read_slot([(false, 80)]), None);
        assert_eq!(read_slot([(true, 80)]), None);
    }
}
