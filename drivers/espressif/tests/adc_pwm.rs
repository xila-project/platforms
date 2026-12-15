#[path = "../src/peripherals/adc/logic.rs"]
mod adc;
#[path = "../src/peripherals/pwm/logic.rs"]
mod pwm;

use adc::{Chip, attenuation_index};
use pwm::{MAXIMUM_DUTY, Reservation, hardware_duty};

#[test]
fn adc1_pin_mapping_uses_the_hardware_channel() {
    for (chip, pin, channel) in [
        (Chip::Esp32, 34, 6),
        (Chip::Esp32C2, 4, 4),
        (Chip::Esp32C3, 0, 0),
        (Chip::Esp32C5, 6, 5),
        (Chip::Esp32C6, 6, 6),
        (Chip::Esp32C61, 3, 1),
        (Chip::Esp32H2, 5, 4),
        (Chip::Esp32P4, 20, 4),
        (Chip::Esp32S2, 10, 9),
        (Chip::Esp32S3, 10, 9),
        (Chip::Esp32S31, 49, 7),
    ] {
        assert_eq!(chip.adc1_channel(pin), Some(channel));
        assert_eq!(chip.adc1_channel(255), None);
    }
}

#[test]
fn adc1_rejects_adc2_pins() {
    assert_eq!(Chip::Esp32.adc1_channel(25), None);
    assert_eq!(Chip::Esp32S2.adc1_channel(11), None);
    assert_eq!(Chip::Esp32S3.adc1_channel(11), None);
    assert_eq!(Chip::Esp32P4.adc1_channel(49), None);
}

#[test]
fn adc_sample_width_matches_the_hardware_code() {
    assert_eq!(Chip::Esp32.resolution_bits(), 12);
    assert_eq!(Chip::Esp32S2.resolution_bits(), 13);
    assert_eq!(Chip::Esp32S3.resolution_bits(), 12);
    assert_eq!(Chip::Esp32S31.resolution_bits(), 13);
}

#[test]
fn adc_attenuation_selects_the_vendor_setting() {
    for (index, tenths_decibel) in [0, 25, 60, 110].into_iter().enumerate() {
        assert_eq!(attenuation_index(tenths_decibel), Some(index));
    }
    assert_eq!(attenuation_index(26), None);
    assert_eq!(attenuation_index(255), None);
}

#[test]
fn pwm_duty_includes_off_and_full_on() {
    assert_eq!(hardware_duty(0), Some(0));
    assert_eq!(hardware_duty(512), Some(512));
    assert_eq!(hardware_duty(MAXIMUM_DUTY), Some(1024));
    assert_eq!(hardware_duty(MAXIMUM_DUTY + 1), None);
}

#[test]
fn pwm_reservation_is_exclusive_until_released() {
    let mut reservation = Reservation::default();
    assert!(reservation.acquire());
    assert!(!reservation.acquire());
    assert!(!reservation.acquire());
    reservation.release();
    assert!(reservation.acquire());
}

#[test]
fn header_inputs_are_on_adc1() {
    assert_eq!(Chip::Esp32.adc1_channel(34), Some(6));
    assert_eq!(Chip::Esp32S3.adc1_channel(10), Some(9));
}

#[path = "../src/peripherals/pwm/pulse.rs"]
mod pulse;

fn settings(frequency: u32, duty: u16, inverted: bool, enabled: bool) -> pulse::Settings {
    let (ticks, slow) = pulse::Settings::period(frequency).unwrap();
    pulse::Settings {
        ticks,
        slow,
        duty,
        inverted,
        enabled,
    }
}

#[test]
fn pulse_period_and_duty_fit_one_hardware_code() {
    use pulse::{MAXIMUM_DUTY, MAXIMUM_HZ, MINIMUM_HZ, Settings};
    assert_eq!(Settings::period(MINIMUM_HZ - 1), None);
    assert_eq!(Settings::period(MAXIMUM_HZ + 1), None);
    // 500 kHz below 100 Hz and 2 MHz from 100 Hz.
    assert_eq!(Settings::period(50), Some((10_000, true)));
    assert_eq!(Settings::period(99), Some((5_051, true)));
    assert_eq!(Settings::period(100), Some((20_000, false)));
    assert_eq!(Settings::period(MINIMUM_HZ), Some((31_250, true)));
    for frequency in [MINIMUM_HZ, 50, 99, 100, 1_000, 13_001, MAXIMUM_HZ] {
        for duty in 0..=MAXIMUM_DUTY {
            for inverted in [true, false] {
                let settings = settings(frequency, duty, inverted, true);
                let ticks = settings.ticks;
                let parts = settings.parts();
                assert!(
                    parts
                        .iter()
                        .all(|(_, duration)| (1..=32767).contains(duration))
                );
                assert_eq!(parts[0].1 + parts[1].1, ticks);
                let active: u16 = parts
                    .iter()
                    .filter(|(high, _)| *high != inverted)
                    .map(|(_, ticks)| ticks)
                    .sum();
                let rounded = (u32::from(ticks) * u32::from(duty) + 500) / 1000;
                let expected = match duty {
                    0 => 0,
                    MAXIMUM_DUTY => u32::from(ticks),
                    // A small request keeps one tick. A large one keeps one low tick.
                    _ => rounded.clamp(1, u32::from(ticks) - 1),
                };
                assert_eq!(u32::from(active), expected);
                // A waveform with two levels starts at the inactive level. A stop
                // leaves the pin at that level, so a switched off output never
                // holds its active level.
                if parts[0].0 != parts[1].0 {
                    assert_eq!(parts[0].0, inverted);
                }
                let disabled = settings_with(settings, false);
                assert!(disabled.parts().iter().all(|(high, _)| *high == inverted));
            }
        }
    }
}

fn settings_with(settings: pulse::Settings, enabled: bool) -> pulse::Settings {
    pulse::Settings {
        enabled,
        ..settings
    }
}

#[test]
fn a_constant_output_keeps_its_level_when_the_pulse_restarts() {
    use pulse::{MAXIMUM_DUTY, MAXIMUM_HZ, MINIMUM_HZ};
    // The idle level between a stop and a restart is the first level of the
    // next pulse. A constant output must not leave its level during that gap.
    for frequency in [MINIMUM_HZ, 50, 100, 1_000, MAXIMUM_HZ] {
        for inverted in [true, false] {
            for (duty, enabled, level) in [
                (MAXIMUM_DUTY, true, !inverted),
                (0, true, inverted),
                (500, false, inverted),
            ] {
                let parts = settings(frequency, duty, inverted, enabled).parts();
                assert_eq!(parts, [(level, parts[0].1), (level, parts[1].1)]);
            }
        }
    }
}

#[test]
fn frequency_reads_back_to_the_nearest_hertz() {
    for frequency in [16, 50, 99, 100, 1_000, 2_000, 5_000, 20_000] {
        assert_eq!(
            settings(frequency, 0, false, true).frequency_hz(),
            frequency
        );
    }
    // 3000 Hz is 666.67 ticks of 2 MHz. The nearest period is 667 ticks.
    assert_eq!(settings(3_000, 0, false, true).frequency_hz(), 2_999);
}
