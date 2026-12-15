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
