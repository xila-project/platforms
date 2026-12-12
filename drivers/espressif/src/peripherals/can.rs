//! Classic CAN over esp-hal's TWAI0 driver.
//!
//! The bit rate and mode are fixed when the driver takes the peripheral and
//! pins. Filters can change while the device is mounted. A filter change
//! restarts TWAI and can discard queued frames.

mod logic;

use core::cell::Cell;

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

use logic::{BitRate, FilterList, capabilities, check_configuration, map_transfer_error};

type ReadinessCallback = fn();

static CALLBACK: Mutex<Cell<Option<ReadinessCallback>>> = Mutex::new(Cell::new(None));
static BUS_ERROR: Mutex<Cell<bool>> = Mutex::new(Cell::new(false));

/// Owns the chip's first TWAI controller.
pub struct EspCan {
    twai: Option<Twai<'static, Blocking>>,
    configuration: BusConfiguration,
    filters: FilterList,
}

impl EspCan {
    /// Configures the pins for an external CAN transceiver. Loopback uses
    /// open-drain transmit and pull-ups so a jumper can connect TX to RX.
    pub fn new(
        peripheral: TWAI0<'static>,
        receive: impl PeripheralInput<'static>,
        transmit: impl PeripheralOutput<'static>,
        configuration: BusConfiguration,
    ) -> Result<Self, Error> {
        check_configuration(configuration, configuration)?;
        let bit_rate = match BitRate::try_from(configuration.nominal_bit_rate)? {
            BitRate::Kilobits125 => BaudRate::B125K,
            BitRate::Kilobits250 => BaudRate::B250K,
            BitRate::Kilobits500 => BaudRate::B500K,
            BitRate::Kilobits1000 => BaudRate::B1000K,
        };
        let mut driver = match configuration.mode {
            Mode::Normal => {
                TwaiConfiguration::new(peripheral, receive, transmit, bit_rate, TwaiMode::Normal)
            }
            Mode::ListenOnly => TwaiConfiguration::new(
                peripheral,
                receive,
                transmit,
                bit_rate,
                TwaiMode::ListenOnly,
            ),
            Mode::Loopback => TwaiConfiguration::new_no_transceiver(
                peripheral,
                receive,
                transmit,
                bit_rate,
                TwaiMode::SelfTest,
            ),
        };

        // Install the handler before enabling any sources. A receive interrupt
        // stays asserted until the receive buffer is empty.
        driver.set_interrupt_handler(interrupt_handler);

        Ok(Self {
            twai: Some(driver.start()),
            configuration,
            filters: FilterList::empty(),
        })
    }

    /// Returns the fixed configuration for the CAN device node.
    pub fn configuration(&self) -> BusConfiguration {
        self.configuration
    }

    fn twai(&self) -> &Twai<'static, Blocking> {
        self.twai.as_ref().expect("TWAI is running")
    }

    fn twai_mut(&mut self) -> &mut Twai<'static, Blocking> {
        self.twai.as_mut().expect("TWAI is running")
    }

    fn receive_frame(&mut self) -> nb::Result<EspTwaiFrame, Error> {
        // Inspect at most the frames that were pending at entry. Incoming
        // traffic must not extend a non-blocking read indefinitely.
        let pending = self.twai().num_available_messages().max(1);
        for _ in 0..pending {
            let frame = self.twai_mut().receive().map_err(map_error)?;
            if self.filters.accepts(frame.id()) {
                return if frame.is_remote_frame() && frame.dlc() > 8 {
                    Err(Error::Bus(ErrorKind::Other).into())
                } else {
                    Ok(frame)
                };
            }
        }
        Err(nb::Error::WouldBlock)
    }
}

impl CanController for EspCan {
    type Frame = EspTwaiFrame;

    fn capabilities(&self) -> Capabilities {
        capabilities(self.configuration)
    }

    fn open(&mut self, configuration: BusConfiguration) -> Result<(), Error> {
        check_configuration(self.configuration, configuration)
    }

    fn try_transmit(&mut self, frame: &EspTwaiFrame) -> nb::Result<(), Error> {
        let frame = match self.configuration.mode {
            Mode::ListenOnly => return Err(Error::Unsupported.into()),
            Mode::Loopback => {
                if frame.is_remote_request() {
                    return Err(Error::Unsupported.into());
                }
                &EspTwaiFrame::new_self_reception(frame.identifier(), frame.data())
                    .ok_or(Error::InvalidArgument)?
            }
            Mode::Normal => frame,
        };
        self.twai_mut().transmit(frame).map_err(map_error)
    }

    fn try_receive(&mut self) -> nb::Result<EspTwaiFrame, Error> {
        let status = TWAI0::regs().status().read();
        if status.bus_off_st().bit_is_set() {
            return Err(Error::BusOff.into());
        }

        let result = if has_overrun() {
            clear_overrun(status.miss_st().bit_is_set());
            Err(Error::Bus(ErrorKind::Overrun).into())
        } else if critical_section::with(|section| BUS_ERROR.borrow(section).replace(false)) {
            Err(Error::Bus(ErrorKind::Other).into())
        } else {
            let result = self.receive_frame();
            if matches!(
                result,
                Err(nb::Error::Other(Error::Bus(ErrorKind::Overrun)))
            ) {
                clear_overrun(true);
            }
            result
        };

        critical_section::with(|section| {
            if CALLBACK.borrow(section).get().is_some() {
                rearm_receive();
            }
        });
        result
    }

    fn readiness(&self) -> Readiness {
        let status = TWAI0::regs().status().read();
        let bus_off = status.bus_off_st().bit_is_set();
        let error =
            has_overrun() || critical_section::with(|section| BUS_ERROR.borrow(section).get());
        Readiness {
            // The FIFO can contain a frame that the format check rejects.
            read: !bus_off && (status.rx_buf_st().bit_is_set() || error),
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
        let filters = FilterList::new(filters)?;
        critical_section::with(|section| {
            if self.twai().is_bus_off() {
                return Err(Error::BusOff);
            }
            let mut driver = self.twai.take().expect("TWAI is running").stop();
            match filters.hardware_filter() {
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
            self.twai = Some(driver.start());
            self.filters = filters;
            BUS_ERROR.borrow(section).set(false);
            if CALLBACK.borrow(section).get().is_some() {
                rearm_receive();
            }
            Ok(())
        })?;
        notify();
        Ok(self.filters.filtering())
    }

    fn bus_status(&self) -> Result<BusStatus, Error> {
        let twai = self.twai();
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
// registers for those operations. The HAL still handles frame I/O.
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
    #[cfg(any(feature = "esp32c6", feature = "esp32h2"))]
    return status.overrun().bit_is_set();

    #[cfg(not(any(feature = "esp32c6", feature = "esp32h2")))]
    status.overrun_st().bit_is_set()
}

fn clear_overrun(discard_head: bool) {
    // HAL receive leaves an invalid frame in the FIFO. Release it and clear
    // the overrun flag so the next call can receive the remaining frames.
    TWAI0::regs().cmd().write(|command| {
        if discard_head {
            command.release_buf().set_bit();
        }

        #[cfg(any(feature = "esp32c6", feature = "esp32h2"))]
        return command.clear_data_overrun().set_bit();

        #[cfg(not(any(feature = "esp32c6", feature = "esp32h2")))]
        command.clr_overrun().set_bit()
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
