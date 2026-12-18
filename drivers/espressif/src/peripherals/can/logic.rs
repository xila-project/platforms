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

pub(super) fn capabilities(configuration: BusConfiguration) -> Capabilities {
    Capabilities {
        classic: true,
        fd: false,
        maximum_nominal_bit_rate: configuration.nominal_bit_rate,
        maximum_data_bit_rate: None,
        hardware_filters: 1,
        hardware_filter_distinguishes_formats: false,
        software_filter_limit: FILTER_LIMIT as u16,
        normal: configuration.mode == Mode::Normal,
        listen_only: configuration.mode == Mode::ListenOnly,
        loopback: configuration.mode == Mode::Loopback,
    }
}

pub(super) fn check_configuration(
    fixed: BusConfiguration,
    requested: BusConfiguration,
) -> Result<(), Error> {
    capabilities(fixed).check_configuration(requested)?;
    if requested.nominal_bit_rate != fixed.nominal_bit_rate {
        return Err(Error::Unsupported);
    }
    Ok(())
}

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
