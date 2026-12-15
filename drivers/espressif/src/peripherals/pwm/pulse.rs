//! One repeating pair of levels. RMT treats a zero duration as an end marker
//! and holds at most 15 bits for each duration (issue 337).

/// Tick rate for 100 Hz and above: 100 ticks at 20 kHz give 1 percent steps.
pub const FAST_HZ: u32 = 2_000_000;
/// Tick rate below 100 Hz. The period needs at most 32,767 ticks, so that
/// every duty leaves each level a duration that fits 15 bits.
pub const SLOW_HZ: u32 = 500_000;
/// First frequency that uses the fast tick rate.
const FAST_FROM_HZ: u32 = 100;
/// 500 kHz divided by 32,767 ticks is 15.26 Hz, rounded up.
pub const MINIMUM_HZ: u32 = 16;
pub const MAXIMUM_HZ: u32 = 20_000;
/// Duty is in per mille. The finest step is one tick of the period.
pub const MAXIMUM_DUTY: u16 = 1000;

#[derive(Clone, Copy)]
pub struct Settings {
    pub ticks: u16,
    pub slow: bool,
    pub duty: u16,
    pub enabled: bool,
    pub inverted: bool,
}

impl Settings {
    /// Returns the period in ticks and whether it uses the slow tick rate.
    pub fn period(frequency_hz: u32) -> Option<(u16, bool)> {
        if !(MINIMUM_HZ..=MAXIMUM_HZ).contains(&frequency_hz) {
            return None;
        }
        let slow = frequency_hz < FAST_FROM_HZ;
        let rate = if slow { SLOW_HZ } else { FAST_HZ };
        Some((((rate + frequency_hz / 2) / frequency_hz) as u16, slow))
    }

    pub fn tick_rate_hz(self) -> u32 {
        if self.slow { SLOW_HZ } else { FAST_HZ }
    }

    /// Frequency of the period, rounded to the nearest hertz.
    pub fn frequency_hz(self) -> u32 {
        let ticks = u32::from(self.ticks);
        (self.tick_rate_hz() + ticks / 2) / ticks
    }

    /// Returns the two (level, duration) halves of one period. A waveform that
    /// changes level starts with the inactive level. Any nonzero
    /// duty below the maximum keeps at least one tick of each level.
    /// A constant level uses both halves, so each fits 15 bits.
    pub fn parts(self) -> [(bool, u16); 2] {
        let scale = u32::from(MAXIMUM_DUTY);
        let ticks = u32::from(self.ticks);
        let duty = if self.enabled {
            u32::from(self.duty)
        } else {
            0
        };
        let mut active = (ticks * duty + scale / 2) / scale;
        if duty != 0 && active == 0 {
            active = 1;
        }
        if duty != scale && active == ticks {
            active = ticks - 1;
        }
        let active = active as u16;
        if active == 0 || active == self.ticks {
            let level = (active != 0) ^ self.inverted;
            let first = self.ticks / 2;
            return [(level, first), (level, self.ticks - first)];
        }
        // The inactive level comes first. A stop leaves the pin at the idle
        // level, which is the first level of the pulse. This way a running
        // output that is switched off does not hold its active level.
        [
            (self.inverted, self.ticks - active),
            (!self.inverted, active),
        ]
    }
}
