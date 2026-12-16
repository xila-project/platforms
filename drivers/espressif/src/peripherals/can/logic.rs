use core::cell::Cell;

use peripherals::can::{
    AcceptanceFilter, BusConfiguration, Capabilities, Error, ErrorKind, Filtering, Frame, Id, Mode,
    StandardId,
};

const FILTER_LIMIT: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BitRate {
    Kilobits125,
    Kilobits250,
    Kilobits500,
    Kilobits1000,
}

impl TryFrom<u32> for BitRate {
    type Error = Error;

    fn try_from(bit_rate: u32) -> Result<Self, Error> {
        match bit_rate {
            0 => Err(Error::InvalidArgument),
            125_000 => Ok(Self::Kilobits125),
            250_000 => Ok(Self::Kilobits250),
            500_000 => Ok(Self::Kilobits500),
            1_000_000 => Ok(Self::Kilobits1000),
            _ => Err(Error::Unsupported),
        }
    }
}

pub(super) const fn capabilities(open_drain_transmit: bool) -> Capabilities {
    Capabilities {
        classic: true,
        fd: false,
        maximum_nominal_bit_rate: 1_000_000,
        maximum_data_bit_rate: None,
        hardware_filters: 1,
        hardware_filter_distinguishes_formats: false,
        software_filter_limit: FILTER_LIMIT as u16,
        normal: !open_drain_transmit,
        listen_only: true,
        loopback: true,
    }
}

pub(super) fn check_configuration(
    open_drain_transmit: bool,
    configuration: BusConfiguration,
) -> Result<BitRate, Error> {
    capabilities(open_drain_transmit).check_configuration(configuration)?;
    BitRate::try_from(configuration.nominal_bit_rate)
}

pub(super) trait TwaiDevice {
    fn restart(&mut self, bit_rate: BitRate, mode: Mode, filter: Option<AcceptanceFilter>);
}

pub(super) fn apply_open<D: TwaiDevice>(
    device: &mut D,
    received: &ReceiveBuffer<impl Frame + Copy>,
    current: &mut BusConfiguration,
    filters: &FilterList,
    open_drain_transmit: bool,
    requested: BusConfiguration,
) -> Result<bool, Error> {
    let bit_rate = check_configuration(open_drain_transmit, requested)?;
    if *current == requested {
        return Ok(false);
    }
    device.restart(bit_rate, requested.mode, filters.hardware_filter());
    received.clear();
    *current = requested;
    Ok(true)
}

pub(super) fn apply_filters<D: TwaiDevice>(
    device: &mut D,
    received: &ReceiveBuffer<impl Frame + Copy>,
    configuration: BusConfiguration,
    filters: &mut FilterList,
    requested: &[AcceptanceFilter],
    open_drain_transmit: bool,
) -> Result<Filtering, Error> {
    let next = FilterList::new(requested)?;
    let bit_rate = check_configuration(open_drain_transmit, configuration)?;
    // An unchanged list needs no restart: restarting would drop an
    // in-flight transmit frame and reset the error counters for nothing.
    if next == *filters {
        return Ok(filters.filtering());
    }
    device.restart(bit_rate, configuration.mode, next.hardware_filter());
    received.clear();
    *filters = next;
    Ok(filters.filtering())
}

/// A classic frame with the requested length separate from the payload.
/// esp-hal 1.3.0 can construct only zero-length remote frames (platforms#330).
#[derive(Clone, Copy, Debug)]
pub struct TwaiFrame<F> {
    pub(super) inner: F,
    length: u8,
}

impl<F: Frame> Frame for TwaiFrame<F> {
    fn new(identifier: impl Into<Id>, data: &[u8]) -> Option<Self> {
        F::new(identifier, data).map(Self::received)
    }

    fn new_remote(identifier: impl Into<Id>, length: usize) -> Option<Self> {
        if length > 8 {
            return None;
        }
        Some(Self {
            inner: F::new_remote(identifier, 0)?,
            length: length as u8,
        })
    }

    fn is_extended(&self) -> bool {
        self.inner.is_extended()
    }

    fn is_remote_frame(&self) -> bool {
        self.inner.is_remote_frame()
    }

    fn id(&self) -> Id {
        self.inner.id()
    }

    fn dlc(&self) -> usize {
        usize::from(self.length)
    }

    fn data(&self) -> &[u8] {
        self.inner.data()
    }
}

const EXTENDED_FORMAT: u8 = 1 << 7;
const REMOTE_REQUEST: u8 = 1 << 6;
const SELF_RECEPTION: u8 = 1 << 4;

impl<F: Frame> TwaiFrame<F> {
    pub(super) fn received(inner: F) -> Self {
        Self {
            length: inner.dlc() as u8,
            inner,
        }
    }

    pub(super) fn remote_header(&self, loopback: bool) -> Option<RemoteHeader> {
        if !self.is_remote_frame() {
            return None;
        }
        let mut flags = REMOTE_REQUEST | self.length;
        if loopback {
            flags |= SELF_RECEPTION;
        }
        // TWAI stores the identifier most significant bit first, left
        // aligned in two or four registers. A remote frame has no payload.
        Some(RemoteHeader(match self.id() {
            Id::Standard(identifier) => {
                let [high, low] = (identifier.as_raw() << 5).to_be_bytes();
                [flags, high, low, 0, 0]
            }
            Id::Extended(identifier) => {
                let [first, second, third, fourth] = (identifier.as_raw() << 3).to_be_bytes();
                [flags | EXTENDED_FORMAT, first, second, third, fourth]
            }
        }))
    }
}

pub(super) struct RemoteHeader([u8; 5]);

impl RemoteHeader {
    pub(super) fn bytes(&self) -> &[u8] {
        if self.0[0] & EXTENDED_FORMAT == 0 {
            &self.0[..3]
        } else {
            &self.0
        }
    }

    pub(super) fn self_reception(&self) -> bool {
        self.0[0] & SELF_RECEPTION != 0
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct FilterList {
    entries: [AcceptanceFilter; FILTER_LIMIT],
    length: usize,
}

impl FilterList {
    pub(super) const fn empty() -> Self {
        Self {
            entries: [AcceptanceFilter::Standard {
                identifier: StandardId::ZERO,
                mask: StandardId::ZERO,
            }; FILTER_LIMIT],
            length: 0,
        }
    }

    pub(super) fn new(filters: &[AcceptanceFilter]) -> Result<Self, Error> {
        let mut list = Self::empty();
        let destination = list
            .entries
            .get_mut(..filters.len())
            .ok_or(Error::Unsupported)?;
        destination.copy_from_slice(filters);
        list.length = filters.len();
        Ok(list)
    }

    pub(super) fn hardware_filter(&self) -> Option<AcceptanceFilter> {
        (self.length == 1).then_some(self.entries[0])
    }

    pub(super) fn filtering(&self) -> Filtering {
        match self.length {
            0 => Filtering::Unfiltered,
            1 => Filtering::Hardware,
            _ => Filtering::SoftwareFallback,
        }
    }

    pub(super) fn accepts(&self, identifier: Id) -> bool {
        // TWAI can also accept identifiers of the other format.
        self.length == 0
            || self.entries[..self.length]
                .iter()
                .any(|filter| filter.matches(identifier))
    }
}

/// Keep the first accepted frame or error until the caller reads it. Only
/// the task probes the FIFO. The interrupt handler never borrows the driver.
pub(super) struct ReceiveBuffer<F>(Cell<Option<Result<F, Error>>>);

impl<F: Frame + Copy> ReceiveBuffer<F> {
    pub(super) const fn new() -> Self {
        Self(Cell::new(None))
    }

    pub(super) fn clear(&self) {
        self.0.set(None);
    }

    pub(super) fn read(
        &self,
        filters: &FilterList,
        pending: u8,
        mut receive: impl FnMut() -> nb::Result<F, Error>,
    ) -> nb::Result<F, Error> {
        if let Some(result) = self.0.take() {
            return result.map_err(nb::Error::Other);
        }

        // New arrivals must not extend a probe or a non-blocking read.
        for _ in 0..pending.max(1) {
            let frame = receive()?;
            if filters.accepts(frame.id()) {
                if frame.is_remote_frame() && frame.dlc() > 8 {
                    return Err(Error::Bus(ErrorKind::Other).into());
                }
                return Ok(frame);
            }
        }
        Err(nb::Error::WouldBlock)
    }

    pub(super) fn probe(
        &self,
        read: impl FnOnce() -> nb::Result<F, Error>,
    ) -> nb::Result<(), Error> {
        let result = match self.0.get() {
            Some(result) => result,
            None => {
                let result = match read() {
                    Ok(frame) => Ok(frame),
                    // Bus-off is a live controller state. Recovery can clear it.
                    Err(error @ (nb::Error::WouldBlock | nb::Error::Other(Error::BusOff))) => {
                        return Err(error);
                    }
                    Err(nb::Error::Other(error)) => Err(error),
                };
                self.0.set(Some(result));
                result
            }
        };
        result.map(|_| ()).map_err(nb::Error::Other)
    }
}

pub(super) fn map_transfer_error<VendorError: embedded_can::Error>(
    error: nb::Error<VendorError>,
    classify: impl FnOnce(VendorError) -> Option<Error>,
) -> nb::Error<Error> {
    error.map(|error| {
        let kind = error.kind();
        classify(error).unwrap_or(Error::Bus(kind))
    })
}
