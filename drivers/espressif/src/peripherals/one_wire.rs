//! Standard-speed 1-Wire over one RMT transmit channel and one receive channel.
//!
//! Use an external pull-up. The output only drives low. Both channels use the
//! same pin, so the receiver measures the bus level, including device pulses.

use esp_hal::{
    Blocking,
    gpio::{DriveMode, Flex, InputPin, Level, OutputConfig, OutputPin},
    rmt::{
        PulseCode, Rmt, RxChannel, RxConfig, RxInstance, RxProgress, TxChannel, TxConfig,
        TxInstance,
    },
    time::{Duration, Instant, Rate},
};
use io_error::Kind;
use peripherals::one_wire::Bus;

#[path = "one_wire_timing.rs"]
mod timing;

use timing::{CaptureStep, Slot, capture_step, presence, read_slot};

const TICK_HZ: u32 = 1_000_000;
const TIMEOUT: Duration = Duration::from_millis(3);
const CAPTURE_CODES: usize = 6;

pub struct RmtBus<'channel> {
    transmit: TxChannel<'channel, Blocking>,
    receive: RxChannel<'channel, Blocking>,
    receive_configuration: RxConfig,
}

impl<'channel> RmtBus<'channel> {
    /// Takes one transmit and one receive channel of `rmt`. Each channel
    /// reserves one memory block. The group clock of `rmt` must divide to
    /// exactly one megahertz.
    pub fn new(
        rmt: &'channel Rmt<'_, Blocking>,
        transmit: impl TxInstance + 'channel,
        receive: impl RxInstance + 'channel,
        pin: impl InputPin + OutputPin + 'channel,
    ) -> Result<Self, Kind> {
        let tick_rate = Rate::from_hz(TICK_HZ);
        let transmit = rmt
            .tx_channel(
                transmit,
                TxConfig::default()
                    .with_tick_rate(tick_rate)
                    .with_idle_level(Level::High),
            )
            .map_err(|_| Kind::InputOutput)?;
        let receive_configuration = RxConfig::default()
            .with_tick_rate(tick_rate)
            .with_idle_ns(idle_nanoseconds(Slot::Read));
        let receive = rmt
            .rx_channel(receive, receive_configuration)
            .map_err(|_| Kind::InputOutput)?;
        if transmit.tick_rate() != tick_rate || receive.tick_rate() != tick_rate {
            return Err(Kind::InputOutput);
        }

        let mut pin = Flex::new(pin);
        pin.set_level(Level::High);
        pin.apply_output_config(&OutputConfig::default().with_drive_mode(DriveMode::OpenDrain));
        pin.set_output_enable(true);

        // These frozen signals keep the open-drain pin configuration when
        // the HAL connects the RMT channels.
        let (input, output) = pin.split();
        Ok(Self {
            transmit: transmit.with_pin(output),
            receive: receive.with_pin(input),
            receive_configuration,
        })
    }

    fn send(&mut self, slot: Slot) -> Result<(), Kind> {
        // The blocking transmission of esp-hal has no time limit. The
        // hardware ends a transmission of one code after at most 960 us.
        self.transmit
            .transmit(&encode(slot))
            .map_err(|_| Kind::InputOutput)
    }

    fn capture(&mut self, slot: Slot, capture: &mut [PulseCode]) -> Result<usize, Kind> {
        let data = encode(slot);
        if matches!(slot, Slot::Reset) {
            self.receive
                .apply_config(
                    &self
                        .receive_configuration
                        .with_idle_ns(idle_nanoseconds(slot)),
                )
                .map_err(|_| Kind::InputOutput)?;
        }

        let result = (|| {
            // Arm the receiver first. Both channels run independently of the
            // processor, so interrupts can remain enabled during the slot.
            let mut reception = self.receive.start_receive();
            self.transmit
                .transmit(&data)
                .map_err(|_| Kind::InputOutput)?;
            let start = Instant::now();
            let mut count = 0;
            loop {
                let done = match reception
                    .poll(&mut capture[count..])
                    .map_err(|_| Kind::InputOutput)?
                {
                    RxProgress::Receiving(copied) => {
                        count += copied;
                        false
                    }
                    RxProgress::Done(copied) => {
                        count += copied;
                        true
                    }
                };
                match capture_step(count, capture.len(), done, start.elapsed() >= TIMEOUT) {
                    CaptureStep::Wait => {}
                    CaptureStep::Finished(count) => return Ok(count),
                    CaptureStep::Overflow => return Err(Kind::InputOutput),
                    CaptureStep::Expired => return Err(Kind::TimedOut),
                }
            }
        })();

        if matches!(slot, Slot::Reset) {
            self.receive
                .apply_config(&self.receive_configuration)
                .map_err(|_| Kind::InputOutput)?;
        }
        result
    }
}

fn idle_nanoseconds(slot: Slot) -> u32 {
    u32::from(slot.idle_threshold()) * (1_000_000_000 / TICK_HZ)
}

impl Bus for RmtBus<'_> {
    fn reset(&mut self) -> Result<bool, Kind> {
        let mut capture = [PulseCode::default(); CAPTURE_CODES];
        let count = self.capture(Slot::Reset, &mut capture)?;
        presence(decode(&capture[..count])).ok_or(Kind::InputOutput)
    }

    fn read_bit(&mut self) -> Result<bool, Kind> {
        let mut capture = [PulseCode::default(); CAPTURE_CODES];
        let count = self.capture(Slot::Read, &mut capture)?;
        read_slot(decode(&capture[..count])).ok_or(Kind::InputOutput)
    }

    fn write_bit(&mut self, bit: bool) -> Result<(), Kind> {
        self.send(Slot::Write(bit))
    }
}

fn encode(slot: Slot) -> [PulseCode; 1] {
    let (low, high) = slot.pulse();
    [PulseCode::new(Level::Low, low, Level::High, high)]
}

fn decode(capture: &[PulseCode]) -> impl Iterator<Item = (bool, u16)> + '_ {
    capture.iter().flat_map(|code| {
        [
            (code.level1() == Level::High, code.length1()),
            (code.level2() == Level::High, code.length2()),
        ]
    })
}
