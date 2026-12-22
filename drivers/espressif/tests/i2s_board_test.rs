//! Host tests of the write loop of the I2S board test
//! (`firmware/espressif/src/i2s_board_test/write.rs`), with the Core I2S mock
//! as the node. The mock ring holds 16 bytes and the hardware never drains
//! it unless a test says so.

use std::{cell::Cell, time::Duration};

use embassy_futures::block_on;
use io_error::Kind;
use peripherals::i2s::{Configuration, I2sController, I2sMock, I2sMockLine};

#[path = "../../../firmware/espressif/src/i2s_board_test/write.rs"]
mod write;

use write::{Waits, write_all};

const TIMEOUT: Duration = Duration::from_millis(500);
const STEP: Duration = Duration::from_millis(1);

fn started_mock() -> (I2sMock<16>, &'static I2sMockLine<16>) {
    let line: &'static I2sMockLine<16> = Box::leak(Box::new(I2sMockLine::new()));
    let mut mock = I2sMock::new(line);
    mock.configure(Configuration::default()).unwrap();
    mock.start().unwrap();
    (mock, line)
}

/// A write of the I2S node: `WouldBlock` when the ring is full.
fn node_write(mock: &mut I2sMock<16>, buffer: &[u8]) -> Result<usize, Kind> {
    let mut copied = 0;
    let result = mock.write_with(&mut |region| {
        let count = region.len().min(buffer.len() - copied);
        region[..count].copy_from_slice(&buffer[copied..copied + count]);
        copied += count;
        count
    });
    match result {
        Ok(0) => Err(Kind::WouldBlock),
        Ok(count) => Ok(count),
        Err(_) => Err(Kind::InvalidState),
    }
}

#[test]
fn readiness_that_never_comes_times_out_within_the_bound() {
    let (mut mock, _) = started_mock();
    let clock = Cell::new(Duration::ZERO);
    let mut waits = Waits::default();
    let result = block_on(write_all(
        &[1; 64],
        TIMEOUT,
        || clock.get(),
        async |part: &[u8]| node_write(&mut mock, part),
        // The sleep of the wait runs to its end.
        async |limit| {
            clock.set(clock.get() + limit);
            Err(Kind::TimedOut)
        },
        &mut waits,
    ));
    assert_eq!(result, Err(Kind::TimedOut));
    assert!(clock.get() <= TIMEOUT);
    assert_eq!(waits.waits, 1);
}

#[test]
fn readiness_that_returns_at_once_still_times_out() {
    // The probe reports space that the write does not accept. Before the
    // bound moved into the write loop, this case never ended.
    let (mut mock, _) = started_mock();
    let clock = Cell::new(Duration::ZERO);
    let mut waits = Waits::default();
    let result = block_on(write_all(
        &[1; 64],
        TIMEOUT,
        || clock.get(),
        async |part: &[u8]| node_write(&mut mock, part),
        async |_| {
            clock.set(clock.get() + STEP);
            Ok(())
        },
        &mut waits,
    ));
    assert_eq!(result, Err(Kind::TimedOut));
    assert!(clock.get() <= TIMEOUT + STEP);
    assert_eq!(waits.waits, 500);
    assert_eq!(waits.blocked, 501);
}

#[test]
fn space_from_the_hardware_completes_the_write() {
    let (mut mock, line) = started_mock();
    let clock = Cell::new(Duration::ZERO);
    let mut waits = Waits::default();
    let sent = Cell::new(0);
    let result = block_on(write_all(
        &[1; 64],
        TIMEOUT,
        || clock.get(),
        async |part: &[u8]| node_write(&mut mock, part),
        // The hardware sends 8 bytes in each period.
        async |_| {
            clock.set(clock.get() + STEP);
            sent.set(sent.get() + line.transmitted(&mut [0; 8]));
            Ok(())
        },
        &mut waits,
    ));
    assert_eq!(result, Ok(()));
    assert_eq!(sent.get() + line.transmitted(&mut [0; 16]), 64);
    assert_eq!(waits.longest, STEP);
    assert_eq!(waits.waits, 6);
}
