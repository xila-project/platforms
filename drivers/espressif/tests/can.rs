#[path = "../src/peripherals/can/logic.rs"]
mod logic;

use logic::{BitRate, FilterList, ReceiveBuffer, check_configuration, map_transfer_error};
use peripherals::can::{
    AcceptanceFilter, BusConfiguration, ClassicFrame, Error, ErrorKind, ExtendedId, Filtering,
    Frame, Mode, StandardId,
};

const CONFIGURATION: BusConfiguration = BusConfiguration {
    nominal_bit_rate: 500_000,
    data_bit_rate: None,
    mode: Mode::Normal,
};

#[test]
fn the_controller_accepts_only_its_fixed_classic_configuration() {
    assert_eq!(BitRate::try_from(500_000), Ok(BitRate::Kilobits500));
    assert_eq!(BitRate::try_from(0), Err(Error::InvalidArgument));
    assert_eq!(BitRate::try_from(499_999), Err(Error::Unsupported));
    assert_eq!(check_configuration(CONFIGURATION, CONFIGURATION), Ok(()));
    for requested in [
        BusConfiguration {
            nominal_bit_rate: 250_000,
            ..CONFIGURATION
        },
        BusConfiguration {
            mode: Mode::Loopback,
            ..CONFIGURATION
        },
        BusConfiguration {
            data_bit_rate: Some(500_000),
            ..CONFIGURATION
        },
    ] {
        assert_eq!(
            check_configuration(CONFIGURATION, requested),
            Err(Error::Unsupported)
        );
    }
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
