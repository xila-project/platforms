use embedded_hal::{i2c::Operation as I2cOperation, spi::Operation as SpiOperation};
#[cfg(any(test, feature = "uart"))]
use peripherals::uart;
use peripherals::{i2c, pwm, spi};

pub(super) const I2C_MAX_FREQUENCY_HZ: u32 = 390_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum I2cFrequency {
    Kilohertz100,
    Kilohertz250,
    Kilohertz390,
}

pub(super) fn i2c_frequency(frequency_hz: u32) -> Result<I2cFrequency, i2c::Error> {
    match frequency_hz {
        100_000 => Ok(I2cFrequency::Kilohertz100),
        250_000 => Ok(I2cFrequency::Kilohertz250),
        I2C_MAX_FREQUENCY_HZ => Ok(I2cFrequency::Kilohertz390),
        _ => Err(i2c::Error::Unsupported),
    }
}

/// One hardware sequence. A read may use a shortcut to start a write.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct I2cPhase {
    pub receive_count: usize,
    pub receive_length: usize,
    pub transmit_count: usize,
    pub transmit_length: usize,
}

impl I2cPhase {
    pub fn next(operations: &[I2cOperation<'_>]) -> Self {
        let mut phase = Self::default();
        for operation in operations {
            match operation {
                I2cOperation::Read(buffer) if phase.transmit_count == 0 => {
                    phase.receive_count += 1;
                    phase.receive_length = phase.receive_length.saturating_add(buffer.len());
                }
                I2cOperation::Read(_) => break,
                I2cOperation::Write(buffer) => {
                    phase.transmit_count += 1;
                    phase.transmit_length = phase.transmit_length.saturating_add(buffer.len());
                }
            }
        }
        phase
    }

    pub fn operation_count(&self) -> usize {
        self.receive_count + self.transmit_count
    }
}

/// Validate the complete request before using the bus. Return the largest
/// receive and transmit buffer sizes needed for any phase.
pub(super) fn i2c_buffer_lengths(
    address: u8,
    mut operations: &[I2cOperation<'_>],
) -> Result<(usize, usize), i2c::Error> {
    if address > 0x7f || operations.is_empty() {
        return Err(i2c::Error::Unsupported);
    }

    let mut receive = 0;
    let mut transmit = 0;
    while !operations.is_empty() {
        let phase = I2cPhase::next(operations);
        let (current, rest) = operations.split_at(phase.operation_count());
        if phase.receive_length > usize::from(u16::MAX)
            || phase.transmit_length > usize::from(u16::MAX)
            || current.iter().any(|operation| match operation {
                I2cOperation::Read(buffer) => buffer.is_empty(),
                I2cOperation::Write(buffer) => buffer.is_empty(),
            })
        {
            return Err(i2c::Error::Unsupported);
        }
        receive = receive.max(phase.receive_length);
        transmit = transmit.max(phase.transmit_length);
        operations = rest;
    }
    Ok((receive, transmit))
}

pub(super) const SPI_FREQUENCIES_HZ: [u32; 7] = [
    125_000, 250_000, 500_000, 1_000_000, 2_000_000, 4_000_000, 8_000_000,
];

/// Return the fastest supported clock at or below the requested limit.
pub(super) fn spi_frequency(limit_hz: u32) -> Result<usize, spi::SpiError> {
    if limit_hz > SPI_FREQUENCIES_HZ[6] {
        return Err(spi::SpiError::FrequencyNotSupported);
    }
    SPI_FREQUENCIES_HZ
        .iter()
        .rposition(|&frequency| frequency <= limit_hz)
        .ok_or(spi::SpiError::FrequencyNotSupported)
}

pub(super) fn validate_spi_word_size(bits_per_word: u8) -> Result<(), spi::SpiError> {
    if bits_per_word == 8 {
        Ok(())
    } else {
        Err(spi::SpiError::BitsPerWordNotSupported)
    }
}

pub(super) fn validate_spi_operation(
    operation: &SpiOperation<'_, u8>,
) -> Result<(), spi::SpiError> {
    match operation {
        SpiOperation::Transfer(read, write) if read.len() != write.len() => {
            Err(spi::SpiError::InvalidSegment)
        }
        _ => Ok(()),
    }
}

pub(super) const ADC_RESOLUTION_BITS: u8 = 12;
// The 600 mV internal reference and gain of 1/6 give a nominal 3600 mV full scale.
pub(super) const ADC_FULL_SCALE_MILLIVOLTS: u32 = 3600;

pub(super) fn adc_code(sample: i16) -> u16 {
    sample.clamp(0, (1 << ADC_RESOLUTION_BITS) - 1) as u16
}

const PWM_CLOCK_HZ: u32 = 16_000_000;
pub(super) const PWM_MIN_FREQUENCY_HZ: u32 = 4;
pub(super) const PWM_MAX_FREQUENCY_HZ: u32 = 1_000_000;
pub(super) const PWM_MAX_DUTY: u16 = u16::MAX;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PwmPeriod {
    pub prescaler_shift: u8,
    pub top: u16,
}

impl PwmPeriod {
    pub fn from_frequency(frequency_hz: u32) -> Result<Self, pwm::Error> {
        if !(PWM_MIN_FREQUENCY_HZ..=PWM_MAX_FREQUENCY_HZ).contains(&frequency_hz) {
            return Err(pwm::Error::InvalidFrequency);
        }

        // Use the fastest counter clock whose period fits the 15-bit top value.
        for prescaler_shift in 0..=7 {
            let clock_hz = PWM_CLOCK_HZ >> prescaler_shift;
            let top = (clock_hz + frequency_hz / 2) / frequency_hz;
            if top <= 0x7fff {
                return Ok(Self {
                    prescaler_shift,
                    top: top as u16,
                });
            }
        }
        Err(pwm::Error::InvalidFrequency)
    }

    pub fn frequency_hz(self) -> u32 {
        (PWM_CLOCK_HZ >> self.prescaler_shift) / u32::from(self.top)
    }

    pub fn compare(self, duty: u16) -> u16 {
        let scale = u32::from(PWM_MAX_DUTY);
        ((u32::from(self.top) * u32::from(duty) + scale / 2) / scale) as u16
    }
}

#[cfg(any(test, feature = "uart"))]
pub(super) const UART_BAUD_RATES: [u32; 18] = [
    1200, 2400, 4800, 9600, 14_400, 19_200, 28_800, 31_250, 38_400, 56_000, 57_600, 76_800,
    115_200, 230_400, 250_000, 460_800, 921_600, 1_000_000,
];

#[cfg(any(test, feature = "uart"))]
pub(super) const UART_CAPABILITIES: uart::Capabilities = uart::Capabilities {
    min_baud_rate: UART_BAUD_RATES[0],
    max_baud_rate: UART_BAUD_RATES[17],
    data_five: false,
    data_six: false,
    data_seven: false,
    data_eight: true,
    stop_two: true,
    parity_even: true,
    parity_odd: false,
    rts_cts: false,
    xon_xoff: false,
};

/// State of the UART transmitter.
#[cfg(any(test, feature = "uart"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum UartTransmitter {
    Idle,
    /// EasyDMA sends the transmit buffer.
    Sending,
    /// STOPTX is requested. Only TXSTOPPED ends this state.
    Stopping,
}

/// Transmit interrupts, as `(DMA end, stopped)`, that a task needs to wait for
/// the end of the current transmitter state.
#[cfg(any(test, feature = "uart"))]
pub(super) const fn uart_transmit_interrupts(state: UartTransmitter) -> (bool, bool) {
    (
        matches!(state, UartTransmitter::Sending),
        matches!(state, UartTransmitter::Stopping),
    )
}

/// Decision of the interrupt handler for the transmit events, as
/// `(DMA end, stopped)`. Each element is true when the handler must disable
/// the interrupt, and the handler wakes the transmit task when either is true.
/// An event counts only when its interrupt is enabled.
#[cfg(any(test, feature = "uart"))]
pub(super) const fn uart_transmit_service(
    enabled: (bool, bool),
    events: (bool, bool),
) -> (bool, bool) {
    (enabled.0 && events.0, enabled.1 && events.1)
}

#[cfg(any(test, feature = "uart"))]
pub(super) fn uart_baud_rate(configuration: &uart::Config) -> Result<usize, uart::Error> {
    UART_CAPABILITIES.check(configuration)?;
    UART_BAUD_RATES
        .binary_search(&configuration.baud_rate)
        .map_err(|_| uart::Error::UnsupportedBaudRate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i2c_accepts_hardware_frequencies_only() {
        assert_eq!(i2c_frequency(100_000), Ok(I2cFrequency::Kilohertz100));
        assert_eq!(i2c_frequency(250_000), Ok(I2cFrequency::Kilohertz250));
        assert_eq!(i2c_frequency(390_000), Ok(I2cFrequency::Kilohertz390));
        for frequency in [0, 10_000, 300_000, 400_000] {
            assert_eq!(i2c_frequency(frequency), Err(i2c::Error::Unsupported));
        }
    }

    #[test]
    fn i2c_groups_adjacent_operations_and_checks_the_whole_transaction() {
        let mut first = [0; 2];
        let mut second = [0; 3];
        let mut third = [0; 4];
        let operations = [
            I2cOperation::Write(&[1]),
            I2cOperation::Write(&[2; 3]),
            I2cOperation::Read(&mut first),
            I2cOperation::Read(&mut second),
            I2cOperation::Write(&[3; 2]),
            I2cOperation::Read(&mut third),
        ];
        assert_eq!(i2c_buffer_lengths(0x7f, &operations), Ok((5, 4)));
        assert_eq!(
            I2cPhase::next(&operations),
            I2cPhase {
                transmit_count: 2,
                transmit_length: 4,
                ..I2cPhase::default()
            }
        );
        assert_eq!(
            I2cPhase::next(&operations[2..]),
            I2cPhase {
                receive_count: 2,
                receive_length: 5,
                transmit_count: 1,
                transmit_length: 2
            }
        );
        assert_eq!(
            I2cPhase::next(&operations[5..]),
            I2cPhase {
                receive_count: 1,
                receive_length: 4,
                ..I2cPhase::default()
            }
        );

        assert_eq!(
            i2c_buffer_lengths(0x80, &operations),
            Err(i2c::Error::Unsupported)
        );
        assert_eq!(i2c_buffer_lengths(0x7f, &[]), Err(i2c::Error::Unsupported));
        assert_eq!(
            i2c_buffer_lengths(
                0x7f,
                &[I2cOperation::Write(&[1]), I2cOperation::Read(&mut [])]
            ),
            Err(i2c::Error::Unsupported)
        );
        assert_eq!(
            i2c_buffer_lengths(0x7f, &[I2cOperation::Write(&[])]),
            Err(i2c::Error::Unsupported)
        );
        static MAXIMUM_WRITE: [u8; u16::MAX as usize] = [0; u16::MAX as usize];
        assert_eq!(
            i2c_buffer_lengths(
                0x7f,
                &[
                    I2cOperation::Write(&MAXIMUM_WRITE),
                    I2cOperation::Write(&[0])
                ]
            ),
            Err(i2c::Error::Unsupported)
        );
    }

    #[test]
    fn spi_rounds_down_and_validates_operations() {
        for (index, frequency_hz) in SPI_FREQUENCIES_HZ.into_iter().enumerate() {
            assert_eq!(spi_frequency(frequency_hz), Ok(index));
        }
        assert_eq!(spi_frequency(3_000_000), Ok(4));
        for limit in [0, 124_999, 8_000_001] {
            assert_eq!(
                spi_frequency(limit),
                Err(spi::SpiError::FrequencyNotSupported)
            );
        }
        assert_eq!(validate_spi_word_size(8), Ok(()));
        assert_eq!(
            validate_spi_word_size(16),
            Err(spi::SpiError::BitsPerWordNotSupported)
        );
        assert_eq!(
            validate_spi_operation(&SpiOperation::Transfer(&mut [0; 2], &[0])),
            Err(spi::SpiError::InvalidSegment)
        );
    }

    #[test]
    fn adc_clamps_single_ended_codes() {
        assert_eq!(ADC_FULL_SCALE_MILLIVOLTS, 3600);
        assert_eq!(adc_code(-1), 0);
        assert_eq!(adc_code(0), 0);
        assert_eq!(adc_code(1234), 1234);
        assert_eq!(adc_code(4095), 4095);
        assert_eq!(adc_code(i16::MAX), 4095);
    }

    #[test]
    fn pwm_preserves_duty_scale_when_the_period_changes() {
        let slow = PwmPeriod::from_frequency(PWM_MIN_FREQUENCY_HZ).unwrap();
        let fast = PwmPeriod::from_frequency(PWM_MAX_FREQUENCY_HZ).unwrap();
        assert_eq!(
            (slow.prescaler_shift, slow.top, slow.frequency_hz()),
            (7, 31_250, 4)
        );
        assert_eq!(
            (fast.prescaler_shift, fast.top, fast.frequency_hz()),
            (0, 16, 1_000_000)
        );
        for period in [slow, fast] {
            assert_eq!(period.compare(0), 0);
            assert_eq!(period.compare(PWM_MAX_DUTY / 2), period.top / 2);
            assert_eq!(period.compare(PWM_MAX_DUTY), period.top);
        }
        for frequency in [0, 3, 1_000_001] {
            assert_eq!(
                PwmPeriod::from_frequency(frequency),
                Err(pwm::Error::InvalidFrequency)
            );
        }
    }

    #[test]
    fn uart_transmit_waiter_wakes_after_a_requested_stop() {
        // A write or drain pends while EasyDMA sends. It waits for the DMA end.
        let waiting = uart_transmit_interrupts(UartTransmitter::Sending);
        assert_eq!(waiting, (true, false));
        // Stopping the transmission aborts the transfer. Only TXSTOPPED follows,
        // so the stop must also enable that interrupt.
        let stopping = uart_transmit_interrupts(UartTransmitter::Stopping);
        assert_eq!(stopping, (false, true));
        let enabled = (waiting.0 || stopping.0, waiting.1 || stopping.1);
        assert_eq!(uart_transmit_service(enabled, (false, true)), (false, true));
        // Without the stop arming, the handler ignores TXSTOPPED: the lost wake.
        assert_eq!(
            uart_transmit_service(waiting, (false, true)),
            (false, false)
        );
    }

    #[test]
    fn uart_transmit_handler_reacts_only_to_enabled_events() {
        assert_eq!(
            uart_transmit_interrupts(UartTransmitter::Idle),
            (false, false)
        );
        assert_eq!(
            uart_transmit_service((true, false), (true, true)),
            (true, false)
        );
        assert_eq!(
            uart_transmit_service((true, true), (true, true)),
            (true, true)
        );
        assert_eq!(
            uart_transmit_service((true, true), (false, false)),
            (false, false)
        );
        assert_eq!(
            uart_transmit_service((false, false), (true, true)),
            (false, false)
        );
    }

    #[test]
    fn uart_accepts_only_supported_baud_rates_and_framing() {
        let mut configuration = uart::Config::default();
        for (index, baud_rate) in UART_BAUD_RATES.into_iter().enumerate() {
            configuration.baud_rate = baud_rate;
            assert_eq!(uart_baud_rate(&configuration), Ok(index));
        }
        configuration.baud_rate = 100_000;
        assert_eq!(
            uart_baud_rate(&configuration),
            Err(uart::Error::UnsupportedBaudRate)
        );
        configuration.baud_rate = 115_200;
        configuration.stop_bits = uart::StopBits::Two;
        configuration.parity = uart::Parity::Even;
        assert_eq!(uart_baud_rate(&configuration), Ok(12));

        configuration.parity = uart::Parity::Odd;
        assert_eq!(
            uart_baud_rate(&configuration),
            Err(uart::Error::UnsupportedParity)
        );
    }
}
