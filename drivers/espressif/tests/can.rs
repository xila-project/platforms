#[path = "../src/peripherals/can/logic.rs"]
mod logic;

use logic::{BitRate, FilterList, check_configuration, map_transfer_error};
use peripherals::can::{
    AcceptanceFilter, BusConfiguration, Error, ErrorKind, ExtendedId, Filtering, Mode, StandardId,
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
