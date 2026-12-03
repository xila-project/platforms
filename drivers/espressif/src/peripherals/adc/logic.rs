//! ADC1 pin maps in hardware channel order, from esp-hal 1.2.2 chip metadata.

#[allow(dead_code, reason = "only one chip is selected for each firmware")]
#[derive(Clone, Copy)]
pub(super) enum Chip {
    Esp32,
    Esp32C2,
    Esp32C3,
    Esp32C5,
    Esp32C6,
    Esp32C61,
    Esp32H2,
    Esp32P4,
    Esp32S2,
    Esp32S3,
    Esp32S31,
}

impl Chip {
    pub(super) fn adc1_channel(self, pin: u8) -> Option<u8> {
        let pins: &[u8] = match self {
            Self::Esp32 => &[36, 37, 38, 39, 32, 33, 34, 35],
            Self::Esp32C2 | Self::Esp32C3 => &[0, 1, 2, 3, 4],
            Self::Esp32C5 => &[1, 2, 3, 4, 5, 6],
            Self::Esp32C6 => &[0, 1, 2, 3, 4, 5, 6],
            Self::Esp32C61 => &[1, 3, 4, 5],
            Self::Esp32H2 => &[1, 2, 3, 4, 5],
            Self::Esp32P4 => &[16, 17, 18, 19, 20, 21, 22, 23],
            Self::Esp32S2 | Self::Esp32S3 => &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
            Self::Esp32S31 => &[42, 43, 44, 45, 46, 47, 48, 49],
        };
        pins.iter()
            .position(|&candidate| candidate == pin)
            .map(|channel| channel as u8)
    }

    pub(super) const fn resolution_bits(self) -> u8 {
        match self {
            Self::Esp32S2 | Self::Esp32S31 => 13,
            _ => 12,
        }
    }
}

/// Attenuation values accepted by this adapter, in tenths of a decibel.
pub(super) const ATTENUATIONS: [u8; 4] = [0, 25, 60, 110];

pub(super) fn attenuation_index(tenths_decibel: u8) -> Option<usize> {
    ATTENUATIONS
        .iter()
        .position(|&attenuation| attenuation == tenths_decibel)
}
