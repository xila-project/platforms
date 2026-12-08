/// Converts vertical wheel movement to whole steps and retains the fractional part.
#[derive(Default)]
pub struct WheelSteps {
    pixels: f64,
    steps: f64,
}

impl WheelSteps {
    pub const PIXELS_PER_STEP: f64 = 42.0;

    /// Converts 42 pixels to one step, matching Core's default scroll distance.
    pub fn add_pixels(&mut self, pixels: f64) -> i16 {
        accumulate(&mut self.pixels, pixels, Self::PIXELS_PER_STEP)
    }

    /// Converts line or page units to steps. Positive values scroll toward the top.
    pub fn add_steps(&mut self, steps: f64) -> i16 {
        accumulate(&mut self.steps, steps, 1.0)
    }
}

fn accumulate(remainder: &mut f64, delta: f64, units_per_step: f64) -> i16 {
    if !delta.is_finite() {
        return 0;
    }
    if delta != 0.0 && delta.is_sign_negative() != remainder.is_sign_negative() {
        *remainder = 0.0;
    }
    let total = delta + *remainder;
    let steps = (total / units_per_step) as i32;
    if let Ok(steps) = i16::try_from(steps) {
        *remainder = total - f64::from(steps) * units_per_step;
        steps
    } else {
        *remainder = 0.0;
        if steps > 0 { i16::MAX } else { i16::MIN }
    }
}

#[cfg(test)]
mod tests {
    use super::WheelSteps;

    #[test]
    fn direction_reversal_discards_the_remainder() {
        let mut wheel = WheelSteps::default();

        assert_eq!(wheel.add_pixels(41.0), 0);
        assert_eq!(wheel.add_pixels(-42.0), -1);

        assert_eq!(wheel.add_steps(-0.75), 0);
        assert_eq!(wheel.add_steps(1.0), 1);
    }
}
