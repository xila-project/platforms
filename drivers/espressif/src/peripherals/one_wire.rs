//! Standard-speed 1-Wire over one RMT transmit channel and one receive channel.
//!
//! Use an external pull-up. The output only drives low. Both channels use the
//! same pin, so the receiver measures the bus level, including device pulses.

use esp_hal::{
    Blocking,
    gpio::{DriveMode, Flex, InputPin, Level, OutputConfig, OutputPin},
    rmt::{
        Channel, PulseCode, Rx, RxChannelConfig, RxChannelCreator, Tx, TxChannelConfig,
        TxChannelCreator,
    },
    time::{Duration, Instant, Rate},
};
use peripherals::one_wire::{Bus, Error};

#[path = "one_wire_timing.rs"]
mod timing;

use timing::{Slot, clock_divider, presence, read_slot};

const TIMEOUT: Duration = Duration::from_millis(3);
const CAPTURE_CODES: usize = 6;

pub struct RmtBus<'channel> {
    transmit: Channel<'channel, Blocking, Tx>,
    receive: Channel<'channel, Blocking, Rx>,
    receive_configuration: RxChannelConfig,
}

impl<'channel> RmtBus<'channel> {
    /// Takes two channels from the same RMT instance. Pass the actual global
    /// clock from `Rmt::frequency()`. Each channel reserves one memory block.
    pub fn new(
        transmit: impl TxChannelCreator<'channel, Blocking>,
        receive: impl RxChannelCreator<'channel, Blocking>,
        clock: Rate,
        pin: impl InputPin + OutputPin + 'channel,
    ) -> Result<Self, Error> {
        let divider = clock_divider(clock.as_hz()).ok_or(Error::Bus)?;
        let transmit = transmit
            .configure_tx(
                &TxChannelConfig::default()
                    .with_clk_divider(divider)
                    .with_idle_output(true)
                    .with_idle_output_level(Level::High),
            )
            .map_err(|_| Error::Bus)?;
        let receive_configuration = RxChannelConfig::default()
            .with_clk_divider(divider)
            .with_idle_threshold(Slot::Read.idle_threshold());
        let receive = receive
            .configure_rx(&receive_configuration)
            .map_err(|_| Error::Bus)?;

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

    fn send(&mut self, slot: Slot) -> Result<(), Error> {
        let data = encode(slot);
        let mut transaction = self
            .transmit
            .reborrow()
            .transmit(&data)
            .map_err(|_| Error::Bus)?;
        wait_until(|| transaction.poll())?;
        transaction.wait().map_err(|_| Error::Bus)?;
        Ok(())
    }

    fn capture(&mut self, slot: Slot, capture: &mut [PulseCode]) -> Result<usize, Error> {
        let data = encode(slot);
        if matches!(slot, Slot::Reset) {
            self.receive
                .apply_config(
                    &self
                        .receive_configuration
                        .with_idle_threshold(slot.idle_threshold()),
                )
                .map_err(|_| Error::Bus)?;
        }

        let result = (|| {
            // Arm the receiver first. Both channels run independently of the
            // processor, so interrupts can remain enabled during the slot.
            let mut receive = self
                .receive
                .reborrow()
                .receive(capture)
                .map_err(|_| Error::Bus)?;
            let mut transmit = self
                .transmit
                .reborrow()
                .transmit(&data)
                .map_err(|_| Error::Bus)?;
            wait_until(|| transmit.poll())?;
            transmit.wait().map_err(|_| Error::Bus)?;
            wait_until(|| receive.poll())?;
            let (count, _) = receive.wait().map_err(|_| Error::Bus)?;
            if count == capture.len() {
                return Err(Error::Bus);
            }
            Ok(count)
        })();

        if matches!(slot, Slot::Reset) {
            self.receive
                .apply_config(&self.receive_configuration)
                .map_err(|_| Error::Bus)?;
        }
        result
    }
}

impl Bus for RmtBus<'_> {
    fn reset(&mut self) -> Result<bool, Error> {
        let mut capture = [PulseCode::default(); CAPTURE_CODES];
        let count = self.capture(Slot::Reset, &mut capture)?;
        presence(decode(&capture[..count])).ok_or(Error::Bus)
    }

    fn read_bit(&mut self) -> Result<bool, Error> {
        let mut capture = [PulseCode::default(); CAPTURE_CODES];
        let count = self.capture(Slot::Read, &mut capture)?;
        read_slot(decode(&capture[..count])).ok_or(Error::Bus)
    }

    fn write_bit(&mut self, bit: bool) -> Result<(), Error> {
        self.send(Slot::Write(bit))
    }
}

fn encode(slot: Slot) -> [PulseCode; 2] {
    let (low, high) = slot.pulse();
    [
        PulseCode::new(Level::Low, low, Level::High, high),
        PulseCode::end_marker(),
    ]
}

fn decode(capture: &[PulseCode]) -> impl Iterator<Item = (bool, u16)> + '_ {
    capture.iter().flat_map(|code| {
        [
            (code.level1() == Level::High, code.length1()),
            (code.level2() == Level::High, code.length2()),
        ]
    })
}

fn wait_until(mut complete: impl FnMut() -> bool) -> Result<(), Error> {
    let start = Instant::now();
    while !complete() {
        if start.elapsed() >= TIMEOUT {
            return Err(Error::Timeout);
        }
    }
    Ok(())
}
