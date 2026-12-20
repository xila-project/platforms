//! Classic CAN over esp-hal's TWAI0 driver.
//!
//! A changed bit rate, mode or filter list restarts TWAI, even from
//! bus-off (leaving reset mode and starting recovery). A restart is
//! expected to halt and drop any in-flight transmit frame already
//! accepted by `try_transmit`; platforms#535 tracks the hardware check.
//! The restart also drains the hardware receive FIFO and software buffer,
//! clears pending bus and overrun errors, and resets both error counters
//! to 0 (the listen-only errata sets the receive counter to 128 on ESP32,
//! ESP32-S2, ESP32-S3 and ESP32-C3).
//!
//! A controller built in `Mode::Loopback` configures open-drain transmit and
//! pull-ups for a bench jumper without a transceiver, and refuses
//! `Mode::Normal` at runtime with `Error::Unsupported`.
//!
//! To report read readiness after exact filtering, `readiness` probes the
//! hardware receive FIFO and buffers at most one accepted frame or receive
//! error until the next `try_receive` call.

mod logic;

use core::cell::{Cell, RefCell};

use critical_section::Mutex;
use esp_hal::{
    Blocking,
    gpio::interconnect::{PeripheralInput, PeripheralOutput},
    handler,
    peripherals::TWAI0,
    twai::{
        BaudRate, EspTwaiError, EspTwaiFrame, Twai, TwaiConfiguration, TwaiInterrupt, TwaiMode,
        filter::{SingleExtendedFilter, SingleStandardFilter},
    },
};
use peripherals::can::{
    AcceptanceFilter, BusConfiguration, BusState, BusStatus, CanController, Capabilities, Error,
    ErrorKind, Filtering, Frame, Mode, Readiness,
};

use logic::{
    BitRate, FilterList, ReceiveBuffer, RemoteHeader, TwaiDevice, apply_filters, apply_open,
    capabilities, check_configuration, map_transfer_error,
};

/// Classic CAN frame with a separate length for remote requests.
pub type CanFrame = logic::TwaiFrame<EspTwaiFrame>;

type ReadinessCallback = fn();

static CALLBACK: Mutex<Cell<Option<ReadinessCallback>>> = Mutex::new(Cell::new(None));
static BUS_ERROR: Mutex<Cell<bool>> = Mutex::new(Cell::new(false));

/// Owns the chip's first TWAI controller.
///
/// `readiness` drains rejected frames from the hardware FIFO and buffers at
/// most one accepted frame or receive error until `try_receive`.
pub struct EspCan {
    twai: RefCell<Option<Twai<'static, Blocking>>>,
    received: ReceiveBuffer<EspTwaiFrame>,
    configuration: BusConfiguration,
    filters: FilterList,
    open_drain_transmit: bool,
}

impl EspCan {
    /// Configures the pins for an external CAN transceiver. Loopback uses
    /// open-drain transmit and pull-ups so a jumper can connect TX to RX, and
    /// rejects switching to normal mode at runtime.
    pub fn new(
        peripheral: TWAI0<'static>,
        receive: impl PeripheralInput<'static>,
        transmit: impl PeripheralOutput<'static>,
        configuration: BusConfiguration,
    ) -> Result<Self, Error> {
        let open_drain_transmit = configuration.mode == Mode::Loopback;
        let bit_rate = baud_rate(check_configuration(open_drain_transmit, configuration)?);
        let mode = twai_mode(configuration.mode);
        let mut driver = if open_drain_transmit {
            TwaiConfiguration::new_no_transceiver(peripheral, receive, transmit, bit_rate, mode)
        } else {
            TwaiConfiguration::new(peripheral, receive, transmit, bit_rate, mode)
        };

        // Install the handler before enabling any sources. The handler masks
        // Receive until the task drains the FIFO.
        driver.set_interrupt_handler(interrupt_handler);

        Ok(Self {
            twai: RefCell::new(Some(driver.start())),
            received: ReceiveBuffer::new(),
            configuration,
            filters: FilterList::empty(),
            open_drain_transmit,
        })
    }

    /// Returns the current configuration for the CAN device node.
    pub fn configuration(&self) -> BusConfiguration {
        self.configuration
    }

    fn twai_mut(&mut self) -> &mut Twai<'static, Blocking> {
        self.twai.get_mut().as_mut().expect("TWAI is running")
    }

    fn available_messages(&self) -> u8 {
        self.twai
            .borrow()
            .as_ref()
            .expect("TWAI is running")
            .num_available_messages()
    }

    fn receive_frame(&self) -> nb::Result<EspTwaiFrame, Error> {
        let mut driver = self.twai.borrow_mut();
        let twai = driver.as_mut().expect("TWAI is running");
        self.received
            .read(&self.filters, twai.num_available_messages(), || {
                twai.receive().map_err(map_error)
            })
    }

    fn receive_until_empty(&self) -> nb::Result<EspTwaiFrame, Error> {
        loop {
            match self.receive_frame() {
                Err(nb::Error::WouldBlock) if self.available_messages() > 0 => continue,
                other => return other,
            }
        }
    }

    // esp-hal 1.3.0 cannot construct a remote frame with a nonzero
    // requested length or self-reception. Keep its transmit checks and
    // write only the remote header for these cases (platforms#330).
    fn transmit_remote(&mut self, header: RemoteHeader) -> nb::Result<(), Error> {
        let registers = TWAI0::regs();
        let status = registers.status().read();
        if status.bus_off_st().bit_is_set() {
            return Err(Error::BusOff.into());
        }
        if status.tx_buf_st().bit_is_clear() {
            let driver = self.twai_mut();
            if driver.transmit_error_count() >= 128 || driver.receive_error_count() >= 128 {
                registers
                    .cmd()
                    .write(|command| command.abort_tx().set_bit());
                return Err(Error::Bus(ErrorKind::Other).into());
            }
            return Err(nb::Error::WouldBlock);
        }
        for (index, &byte) in header.bytes().iter().enumerate() {
            // SAFETY: Each of the first five data registers holds one byte.
            registers
                .data(index)
                .write(|data| unsafe { data.tx_byte().bits(byte) });
        }
        registers.cmd().write(|command| {
            if header.self_reception() {
                command.self_rx_req().set_bit()
            } else {
                command.tx_req().set_bit()
            }
        });
        Ok(())
    }
}

impl CanController for EspCan {
    type Frame = CanFrame;

    fn capabilities(&self) -> Capabilities {
        capabilities(self.open_drain_transmit)
    }

    fn open(&mut self, configuration: BusConfiguration) -> Result<(), Error> {
        let mut device = RunningTwai(&mut self.twai);
        if apply_open(
            &mut device,
            &self.received,
            &mut self.configuration,
            &self.filters,
            self.open_drain_transmit,
            configuration,
        )? {
            notify();
        }
        Ok(())
    }

    fn try_transmit(&mut self, frame: &CanFrame) -> nb::Result<(), Error> {
        let loopback = match self.configuration.mode {
            Mode::ListenOnly => return Err(Error::Unsupported.into()),
            Mode::Normal => false,
            Mode::Loopback => true,
        };
        let inner = &frame.inner;
        // The HAL can send the original frame when its length and
        // self-reception bit already match this request.
        if !loopback && !inner.is_self_reception() && inner.data_length_code() == frame.dlc() {
            return self.twai_mut().transmit(inner).map_err(map_error);
        }
        if let Some(header) = frame.remote_header(loopback) {
            return self.transmit_remote(header);
        }
        let data = if loopback {
            EspTwaiFrame::new_self_reception(inner.identifier(), inner.data())
        } else {
            // A frame received in self-test can be sent again in normal mode.
            EspTwaiFrame::new(inner.identifier(), inner.data())
        }
        .ok_or(Error::InvalidArgument)?;
        self.twai_mut().transmit(&data).map_err(map_error)
    }

    fn try_receive(&mut self) -> nb::Result<CanFrame, Error> {
        let status = TWAI0::regs().status().read();
        if status.bus_off_st().bit_is_set() {
            return Err(Error::BusOff.into());
        }

        let result = if has_overrun() {
            // The original ESP32 has no per-entry miss flag. esp-hal
            // releases each lost entry and clears the flag at the end, but
            // returns WouldBlock when the FIFO is already empty.
            #[cfg(feature = "esp32")]
            {
                if self.available_messages() == 0 {
                    clear_overrun(false);
                    Err(Error::Bus(ErrorKind::Overrun).into())
                } else {
                    self.receive_frame()
                }
            }
            #[cfg(not(feature = "esp32"))]
            {
                clear_overrun(status.miss_st().bit_is_set());
                Err(Error::Bus(ErrorKind::Overrun).into())
            }
        } else if critical_section::with(|section| BUS_ERROR.borrow(section).replace(false)) {
            Err(Error::Bus(ErrorKind::Other).into())
        } else {
            // esp-hal 1.3 releases an overrun entry itself.
            self.receive_until_empty()
        };
        rearm_after_receive();
        if matches!(result, Err(nb::Error::WouldBlock)) && self.available_messages() > 0 {
            notify();
        }
        result.map(CanFrame::received)
    }

    fn readiness(&self) -> Readiness {
        let status = TWAI0::regs().status().read();
        let mut bus_off = status.bus_off_st().bit_is_set();
        let mut error =
            has_overrun() || critical_section::with(|section| BUS_ERROR.borrow(section).get());
        let mut read = error;
        if !bus_off && !error {
            loop {
                match self.received.probe(|| self.receive_until_empty()) {
                    Ok(()) => {
                        read = true;
                        break;
                    }
                    // The interrupt handler masks Receive until the FIFO is
                    // drained. Check again after enabling Receive so a frame
                    // that arrives right before re-arm is not missed even if
                    // Receive is edge-triggered.
                    Err(nb::Error::WouldBlock) => {
                        rearm_after_receive();
                        if self.available_messages() == 0 {
                            break;
                        }
                    }
                    Err(nb::Error::Other(Error::BusOff)) => {
                        bus_off = true;
                        break;
                    }
                    Err(nb::Error::Other(_)) => {
                        read = true;
                        error = true;
                        break;
                    }
                }
            }
        }
        Readiness {
            read: !bus_off && read,
            write: !bus_off
                && status.tx_buf_st().bit_is_set()
                && self.configuration.mode != Mode::ListenOnly,
            error: bus_off || status.err_st().bit_is_set() || error,
        }
    }

    fn set_readiness_callback(&mut self, callback: fn()) {
        critical_section::with(|section| {
            CALLBACK.borrow(section).set(Some(callback));
            let registers = TWAI0::regs();
            let _ = registers.int_raw().read();
            enable_interrupts(true);
        });
        callback();
    }

    fn set_filters(&mut self, filters: &[AcceptanceFilter]) -> Result<Filtering, Error> {
        let mut device = RunningTwai(&mut self.twai);
        let filtering = apply_filters(
            &mut device,
            &self.received,
            self.configuration,
            &mut self.filters,
            filters,
            self.open_drain_transmit,
        )?;
        notify();
        Ok(filtering)
    }

    fn bus_status(&self) -> Result<BusStatus, Error> {
        let driver = self.twai.borrow();
        let twai = driver.as_ref().expect("TWAI is running");
        let transmit_error_count = u16::from(twai.transmit_error_count());
        let receive_error_count = u16::from(twai.receive_error_count());
        let state = if twai.is_bus_off() {
            BusState::BusOff
        } else if transmit_error_count >= 128 || receive_error_count >= 128 {
            BusState::ErrorPassive
        } else {
            BusState::ErrorActive
        };

        Ok(BusStatus {
            state,
            transmit_error_count,
            receive_error_count,
        })
    }

    fn recover_bus_off(&mut self) -> Result<(), Error> {
        // The controller clears reset mode at the start of recovery. Leave
        // an active recovery in progress when another request arrives.
        if TWAI0::regs().mode().read().reset_mode().bit_is_set() {
            self.twai_mut().initiate_recovery();
        }
        Ok(())
    }
}

impl Drop for EspCan {
    fn drop(&mut self) {
        critical_section::with(|section| {
            enable_interrupts(false);
            CALLBACK.borrow(section).set(None);
            BUS_ERROR.borrow(section).set(false);
        });
    }
}

struct RunningTwai<'a>(&'a mut RefCell<Option<Twai<'static, Blocking>>>);

impl TwaiDevice for RunningTwai<'_> {
    fn restart(&mut self, bit_rate: BitRate, mode: Mode, filter: Option<AcceptanceFilter>) {
        // Reset mode is already active in bus-off, so stopping and starting
        // works from bus-off as well as normal operation.
        critical_section::with(|section| {
            let mut driver = self.0.get_mut().take().expect("TWAI is running").stop();
            driver.set_baud_rate(baud_rate(bit_rate));
            driver.set_operating_mode(twai_mode(mode));
            match filter {
                Some(AcceptanceFilter::Standard { identifier, mask }) => {
                    driver.set_filter(SingleStandardFilter::new_from_code_mask(
                        identifier.into(),
                        mask.into(),
                        false,
                        false,
                        [0; 2],
                        [0; 2],
                    ));
                }
                Some(AcceptanceFilter::Extended { identifier, mask }) => {
                    driver.set_filter(SingleExtendedFilter::new_from_code_mask(
                        identifier.into(),
                        mask.into(),
                        false,
                        false,
                    ));
                }
                None => driver.set_filter(SingleStandardFilter::new(
                    b"xxxxxxxxxxx",
                    b"x",
                    [b"xxxxxxxx", b"xxxxxxxx"],
                )),
            }
            let twai = driver.start();
            twai.clear_receive_fifo();
            if has_overrun() {
                clear_overrun(false);
            }
            *self.0.get_mut() = Some(twai);
            BUS_ERROR.borrow(section).set(false);
            if CALLBACK.borrow(section).get().is_some() {
                rearm_receive();
            }
        });
    }
}

fn baud_rate(bit_rate: BitRate) -> BaudRate {
    match bit_rate {
        BitRate::Kilobits125 => BaudRate::B125K,
        BitRate::Kilobits250 => BaudRate::B250K,
        BitRate::Kilobits500 => BaudRate::B500K,
        BitRate::Kilobits1000 => BaudRate::B1000K,
    }
}

fn twai_mode(mode: Mode) -> TwaiMode {
    match mode {
        Mode::Normal => TwaiMode::Normal,
        Mode::ListenOnly => TwaiMode::ListenOnly,
        Mode::Loopback => TwaiMode::SelfTest,
    }
}

fn map_error(error: nb::Error<EspTwaiError>) -> nb::Error<Error> {
    map_transfer_error(error, |error| match error {
        EspTwaiError::BusOff => Some(Error::BusOff),
        EspTwaiError::InvalidDataLength(_) => Some(Error::InvalidArgument),
        _ => None,
    })
}

fn notify() {
    if let Some(callback) = critical_section::with(|section| CALLBACK.borrow(section).get()) {
        callback();
    }
}

const INTERRUPTS: [TwaiInterrupt; 5] = [
    TwaiInterrupt::Receive,
    TwaiInterrupt::Transmit,
    TwaiInterrupt::BusError,
    TwaiInterrupt::ErrorPassive,
    TwaiInterrupt::ErrorWarning,
];

// The blocking HAL can bind a handler but exposes no public API to inspect
// readiness, acknowledge interrupts or mask the receive source. Use its PAC
// registers for those operations.
fn enable_interrupts(enabled: bool) {
    TWAI0::regs().int_ena().modify(|_, enable| {
        for source in INTERRUPTS {
            match source {
                TwaiInterrupt::Receive => enable.rx_int_ena().bit(enabled),
                TwaiInterrupt::Transmit => enable.tx_int_ena().bit(enabled),
                TwaiInterrupt::BusError => enable.bus_err_int_ena().bit(enabled),
                TwaiInterrupt::ErrorPassive => enable.err_passive_int_ena().bit(enabled),
                TwaiInterrupt::ErrorWarning => enable.err_warn_int_ena().bit(enabled),
                _ => unreachable!(),
            };
        }
        enable.overrun_int_ena().bit(enabled)
    });
}

fn has_overrun() -> bool {
    let status = TWAI0::regs().status().read();
    #[cfg(any(feature = "esp32c6", feature = "esp32h2", feature = "esp32p4"))]
    return status.overrun().bit_is_set();

    #[cfg(not(any(feature = "esp32c6", feature = "esp32h2", feature = "esp32p4")))]
    status.overrun_st().bit_is_set()
}

fn clear_overrun(discard_head: bool) {
    // This path detects an overrun before HAL receive. Release only a
    // missing entry. A complete frame can precede the overrun.
    TWAI0::regs().cmd().write(|command| {
        if discard_head {
            command.release_buf().set_bit();
        }

        #[cfg(any(feature = "esp32c6", feature = "esp32h2", feature = "esp32p4"))]
        return command.clear_data_overrun().set_bit();

        #[cfg(not(any(feature = "esp32c6", feature = "esp32h2", feature = "esp32p4")))]
        command.clr_overrun().set_bit()
    });
}

fn rearm_after_receive() {
    critical_section::with(|section| {
        if CALLBACK.borrow(section).get().is_some() {
            rearm_receive();
        }
    });
}

fn rearm_receive() {
    TWAI0::regs()
        .int_ena()
        .modify(|_, enable| enable.rx_int_ena().set_bit());
}

#[handler]
fn interrupt_handler() {
    let ready = critical_section::with(|section| {
        let registers = TWAI0::regs();
        // Reading INT_RAW acknowledges the edge-triggered sources. Mask
        // Receive until the next read so the pending FIFO cannot flood the CPU.
        let pending = registers.int_raw().read();
        let receive = pending.rx_int_st().bit_is_set()
            && registers.int_ena().read().rx_int_ena().bit_is_set();
        if receive {
            registers
                .int_ena()
                .modify(|_, enable| enable.rx_int_ena().clear_bit());
        }
        let bus_error = pending.bus_err_int_st().bit_is_set();
        if bus_error {
            let _ = registers.err_code_cap().read();
            BUS_ERROR.borrow(section).set(true);
        }
        // The TRM says that a transmit interrupt that occurs in the same APB
        // cycle as the INT_RAW read is lost. A free transmit buffer shows it.
        let transmit =
            pending.tx_int_st().bit_is_set() || registers.status().read().tx_buf_st().bit_is_set();
        receive
            || bus_error
            || transmit
            || pending.err_passive_int_st().bit_is_set()
            || pending.err_warn_int_st().bit_is_set()
            || pending.overrun_int_st().bit_is_set()
    });
    if ready {
        notify();
    }
}
