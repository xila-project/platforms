#[path = "../src/peripherals/can/logic.rs"]
mod logic;

use logic::{
    BitRate, FilterList, ReceiveBuffer, TwaiFrame, capabilities, check_configuration,
    map_transfer_error,
};
use peripherals::can::{
    AcceptanceFilter, BusConfiguration, ClassicFrame, Error, ErrorKind, ExtendedId, Filtering,
    Frame, Id, Mode, StandardId,
};

const CONFIGURATION: BusConfiguration = BusConfiguration {
    nominal_bit_rate: 500_000,
    data_bit_rate: None,
    mode: Mode::Normal,
};

#[test]
fn the_controller_accepts_the_four_classic_rates_in_all_three_modes() {
    let limits = capabilities();
    assert!(limits.classic && !limits.fd);
    assert_eq!(limits.maximum_nominal_bit_rate, 1_000_000);
    assert_eq!(limits.maximum_data_bit_rate, None);
    assert!(limits.normal && limits.listen_only && limits.loopback);
    for mode in [Mode::Normal, Mode::ListenOnly, Mode::Loopback] {
        for (nominal_bit_rate, expected) in [
            (125_000, BitRate::Kilobits125),
            (250_000, BitRate::Kilobits250),
            (500_000, BitRate::Kilobits500),
            (1_000_000, BitRate::Kilobits1000),
        ] {
            assert_eq!(
                check_configuration(BusConfiguration {
                    nominal_bit_rate,
                    mode,
                    ..CONFIGURATION
                }),
                Ok(expected)
            );
        }
    }
}

#[test]
fn invalid_rates_and_flexible_data_rates_fail_validation() {
    for (nominal_bit_rate, data_bit_rate, error) in [
        (0, None, Error::InvalidArgument),
        (499_999, None, Error::Unsupported),
        (1_000_001, None, Error::Unsupported),
        (500_000, Some(0), Error::InvalidArgument),
        (500_000, Some(500_000), Error::Unsupported),
    ] {
        assert_eq!(
            check_configuration(BusConfiguration {
                nominal_bit_rate,
                data_bit_rate,
                ..CONFIGURATION
            }),
            Err(error)
        );
    }
}

type TestFrame = TwaiFrame<ClassicFrame>;

#[test]
fn remote_frames_keep_all_classic_request_lengths_without_a_payload() {
    for identifier in [
        Id::Standard(StandardId::new(0x125).unwrap()),
        Id::Extended(ExtendedId::new(0x1234567).unwrap()),
    ] {
        for length in 0..=8 {
            let frame = TestFrame::new_remote(identifier, length).unwrap();
            let received =
                TestFrame::received(ClassicFrame::new_remote(identifier, length).unwrap());
            for frame in [frame, received] {
                assert!(frame.is_remote_frame());
                assert_eq!(frame.id(), identifier);
                assert_eq!(frame.dlc(), length);
                assert!(frame.data().is_empty());
                for loopback in [false, true] {
                    let header = frame.remote_header(loopback).unwrap();
                    let flags = (length as u8) | if loopback { 0x50 } else { 0x40 };
                    match identifier {
                        Id::Standard(_) => assert_eq!(header.bytes(), [flags, 0x24, 0xa0]),
                        Id::Extended(_) => {
                            assert_eq!(header.bytes(), [flags | 0x80, 0x09, 0x1a, 0x2b, 0x38])
                        }
                    }
                    assert_eq!(header.self_reception(), loopback);
                }
            }
        }
        assert!(TestFrame::new_remote(identifier, 9).is_none());
        assert!(TestFrame::new_remote(identifier, usize::MAX).is_none());
    }
}

#[test]
fn data_frames_keep_the_vendor_payload_and_never_request_remote_transmission() {
    let data = [1, 2, 3, 4, 5, 6, 7, 8];
    for length in 0..=8 {
        let frame = TestFrame::new(ExtendedId::MAX, &data[..length]).unwrap();
        assert_eq!(frame.dlc(), length);
        assert!(frame.is_extended());
        assert!(!frame.is_remote_frame());
        assert_eq!(frame.data(), &data[..length]);
        assert!(frame.remote_header(false).is_none());
        assert!(frame.remote_header(true).is_none());
    }
    assert!(TestFrame::new(StandardId::ZERO, &[0; 9]).is_none());
}

#[test]
fn the_filter_plan_uses_one_hardware_slot_and_requires_an_exact_format() {
    let standard = AcceptanceFilter::Standard {
        identifier: StandardId::new(0x125).unwrap(),
        mask: StandardId::new(0x7fc).unwrap(),
    };
    let extended = AcceptanceFilter::Extended {
        identifier: ExtendedId::new(0x125).unwrap(),
        mask: ExtendedId::MAX,
    };
    let empty = FilterList::new(&[]).unwrap();
    assert_eq!(empty.filtering(), Filtering::Unfiltered);
    assert_eq!(empty.hardware_filter(), None);
    assert!(empty.accepts(StandardId::ZERO.into()));

    let single = FilterList::new(&[standard]).unwrap();
    assert_eq!(single.filtering(), Filtering::Hardware);
    assert_eq!(single.hardware_filter(), Some(standard));
    assert!(single.accepts(StandardId::new(0x127).unwrap().into()));
    assert!(!single.accepts(StandardId::new(0x128).unwrap().into()));
    assert!(!single.accepts(ExtendedId::new(0x125 << 18).unwrap().into()));

    let mixed = FilterList::new(&[standard, extended]).unwrap();
    assert_eq!(mixed.filtering(), Filtering::SoftwareFallback);
    assert_eq!(mixed.hardware_filter(), None);
    assert!(mixed.accepts(ExtendedId::new(0x125).unwrap().into()));
    assert!(matches!(
        FilterList::new(&[standard; 17]),
        Err(Error::Unsupported)
    ));
}

#[test]
fn the_error_mapping_keeps_bus_off_overrun_and_would_block_distinct() {
    assert_eq!(
        map_transfer_error(nb::Error::Other(ErrorKind::Overrun), |_| None),
        nb::Error::Other(Error::Bus(ErrorKind::Overrun))
    );
    assert_eq!(
        map_transfer_error(nb::Error::Other(ErrorKind::Other), |_| Some(Error::BusOff)),
        nb::Error::Other(Error::BusOff)
    );
    assert_eq!(
        map_transfer_error::<ErrorKind>(nb::Error::WouldBlock, |_| unreachable!()),
        nb::Error::WouldBlock
    );
}

#[test]
fn readiness_discards_only_rejected_frames_and_preserves_receive_order() {
    let identifier = StandardId::new(0x125).unwrap();
    let alias = ExtendedId::new(0x125 << 18).unwrap();
    let standard = AcceptanceFilter::Standard {
        identifier,
        mask: StandardId::MAX,
    };
    let extended = AcceptanceFilter::Extended {
        identifier: ExtendedId::MAX,
        mask: ExtendedId::MAX,
    };
    for filters in [&[standard][..], &[standard, extended]] {
        let filters = FilterList::new(filters).unwrap();
        let buffer = ReceiveBuffer::new();
        let rejected = ClassicFrame::new(alias, &[0]).unwrap();
        let first = ClassicFrame::new(identifier, &[1]).unwrap();
        let second = ClassicFrame::new_remote(identifier, 8).unwrap();
        let mut frames = [rejected, rejected, first, second].into_iter();
        let mut receive = || frames.next().ok_or(nb::Error::WouldBlock);

        // Only the first frame was pending at entry.
        assert_eq!(
            buffer.probe(|| buffer.read(&filters, 1, &mut receive)),
            Err(nb::Error::WouldBlock)
        );
        assert_eq!(
            buffer.probe(|| buffer.read(&filters, 3, &mut receive)),
            Ok(())
        );
        assert_eq!(
            buffer.probe(|| panic!("read past a buffered frame")),
            Ok(())
        );
        assert_eq!(buffer.read(&filters, 1, &mut receive), Ok(first));
        assert_eq!(buffer.read(&filters, 1, &mut receive), Ok(second));
        assert_eq!(
            buffer.read(&filters, 0, &mut receive),
            Err(nb::Error::WouldBlock)
        );
    }
}

#[test]
fn software_filter_rejects_an_entire_batch_before_the_next_wakeup() {
    let filters = FilterList::new(&[
        AcceptanceFilter::Standard {
            identifier: StandardId::ZERO,
            mask: StandardId::MAX,
        },
        AcceptanceFilter::Extended {
            identifier: ExtendedId::MAX,
            mask: ExtendedId::MAX,
        },
    ])
    .unwrap();
    let buffer = ReceiveBuffer::new();
    let rejected = ClassicFrame::new(StandardId::MAX, &[]).unwrap();
    let mut attempts = 0;
    assert_eq!(
        buffer.probe(|| buffer.read(&filters, 7, || {
            attempts += 1;
            Ok(rejected)
        })),
        Err(nb::Error::WouldBlock)
    );
    assert_eq!(attempts, 7);
    let accepted = ClassicFrame::new(ExtendedId::MAX, &[42]).unwrap();
    assert_eq!(
        buffer.probe(|| buffer.read(&filters, 1, || Ok(accepted))),
        Ok(())
    );
    buffer.clear();
    assert_eq!(
        buffer.read(&filters, 0, || Err(nb::Error::WouldBlock)),
        Err(nb::Error::WouldBlock)
    );
}

#[test]
fn probes_preserve_receive_errors_but_do_not_latch_bus_off() {
    let filters = FilterList::empty();
    let buffer = ReceiveBuffer::<ClassicFrame>::new();
    assert_eq!(
        buffer.probe(|| Err(Error::BusOff.into())),
        Err(Error::BusOff.into())
    );
    let overrun = nb::Error::Other(Error::Bus(ErrorKind::Overrun));
    assert_eq!(buffer.probe(|| Err(overrun)), Err(overrun));
    assert_eq!(buffer.probe(|| unreachable!()), Err(overrun));
    assert_eq!(buffer.read(&filters, 0, || unreachable!()), Err(overrun));
    assert_eq!(
        buffer.probe(|| Err(nb::Error::WouldBlock)),
        Err(nb::Error::WouldBlock)
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RawFrame {
    identifier: Id,
    remote: bool,
    dlc: usize,
}

impl Frame for RawFrame {
    fn new(identifier: impl Into<Id>, data: &[u8]) -> Option<Self> {
        (data.len() <= 8).then(|| Self {
            identifier: identifier.into(),
            remote: false,
            dlc: data.len(),
        })
    }

    fn new_remote(identifier: impl Into<Id>, length: usize) -> Option<Self> {
        Some(Self {
            identifier: identifier.into(),
            remote: true,
            dlc: length,
        })
    }

    fn is_extended(&self) -> bool {
        matches!(self.identifier, Id::Extended(_))
    }

    fn is_remote_frame(&self) -> bool {
        self.remote
    }

    fn id(&self) -> Id {
        self.identifier
    }

    fn dlc(&self) -> usize {
        self.dlc
    }

    fn data(&self) -> &[u8] {
        &[]
    }
}

#[test]
fn extended_frame_is_accepted_after_dropped_frame_in_same_pass() {
    let standard = AcceptanceFilter::Standard {
        identifier: StandardId::new(0x125).unwrap(),
        mask: StandardId::MAX,
    };
    let extended_id = ExtendedId::new(0x123_4567).unwrap();
    let extended = AcceptanceFilter::Extended {
        identifier: extended_id,
        mask: ExtendedId::MAX,
    };
    let filters = FilterList::new(&[standard, extended]).unwrap();
    let buffer = ReceiveBuffer::new();
    let dropped = ClassicFrame::new(StandardId::new(0x124).unwrap(), &[1]).unwrap();
    let accepted = ClassicFrame::new(extended_id, &[2, 3]).unwrap();
    let mut frames = [dropped, accepted].into_iter();
    let mut receive = || frames.next().ok_or(nb::Error::WouldBlock);

    assert_eq!(
        buffer.probe(|| buffer.read(&filters, 2, &mut receive)),
        Ok(())
    );
    assert_eq!(buffer.read(&filters, 0, &mut receive), Ok(accepted));
    assert_eq!(
        buffer.read(&filters, 0, &mut receive),
        Err(nb::Error::WouldBlock)
    );
}

#[test]
fn partial_masks_accept_dont_care_bits_and_reject_mismatches() {
    let standard = AcceptanceFilter::Standard {
        identifier: StandardId::new(0x124).unwrap(),
        mask: StandardId::new(0x7fc).unwrap(),
    };
    let extended = AcceptanceFilter::Extended {
        identifier: ExtendedId::new(0x123_4560).unwrap(),
        mask: ExtendedId::new(0x1fff_fff8).unwrap(),
    };
    let filters = FilterList::new(&[standard, extended]).unwrap();
    let buffer = ReceiveBuffer::new();
    let dropped_standard = ClassicFrame::new(StandardId::new(0x128).unwrap(), &[0]).unwrap();
    let accepted_standard = ClassicFrame::new(StandardId::new(0x127).unwrap(), &[1]).unwrap();
    let dropped_extended = ClassicFrame::new(ExtendedId::new(0x123_4568).unwrap(), &[2]).unwrap();
    let accepted_extended = ClassicFrame::new(ExtendedId::new(0x123_4567).unwrap(), &[3]).unwrap();
    let mut frames = [
        dropped_standard,
        accepted_standard,
        dropped_extended,
        accepted_extended,
    ]
    .into_iter();
    let mut receive = || frames.next().ok_or(nb::Error::WouldBlock);

    assert_eq!(
        buffer.probe(|| buffer.read(&filters, 4, &mut receive)),
        Ok(())
    );
    assert_eq!(
        buffer.read(&filters, 0, &mut receive),
        Ok(accepted_standard)
    );
    assert_eq!(
        buffer.probe(|| buffer.read(&filters, 2, &mut receive)),
        Ok(())
    );
    assert_eq!(
        buffer.read(&filters, 0, &mut receive),
        Ok(accepted_extended)
    );
}

#[test]
fn remote_frame_with_dlc_above_eight_is_saved_as_bus_other_error() {
    let filters = FilterList::empty();
    let buffer = ReceiveBuffer::<RawFrame>::new();
    let invalid = RawFrame::new_remote(StandardId::new(0x125).unwrap(), 9).unwrap();
    let error = nb::Error::Other(Error::Bus(ErrorKind::Other));

    assert_eq!(
        buffer.probe(|| buffer.read(&filters, 1, || Ok(invalid))),
        Err(error)
    );
    assert_eq!(buffer.probe(|| unreachable!()), Err(error));
    assert_eq!(buffer.read(&filters, 0, || unreachable!()), Err(error));
    assert_eq!(
        buffer.probe(|| Err(nb::Error::WouldBlock)),
        Err(nb::Error::WouldBlock)
    );
}

#[test]
fn read_checks_one_frame_even_when_pending_is_zero() {
    let filters = FilterList::empty();
    let buffer = ReceiveBuffer::new();
    let accepted = ClassicFrame::new(StandardId::new(0x125).unwrap(), &[9]).unwrap();
    let mut frames = [accepted].into_iter();
    let mut receive = || frames.next().ok_or(nb::Error::WouldBlock);

    assert_eq!(
        buffer.probe(|| buffer.read(&filters, 0, &mut receive)),
        Ok(())
    );
    assert_eq!(buffer.read(&filters, 0, &mut receive), Ok(accepted));
    assert_eq!(
        buffer.read(&filters, 0, &mut receive),
        Err(nb::Error::WouldBlock)
    );
}
