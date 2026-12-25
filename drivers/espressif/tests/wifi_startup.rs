#[path = "../src/wifi/startup.rs"]
mod startup;

use std::cell::Cell;

use embassy_futures::block_on;
use io_error::{Kind, Result};
use startup::{Boot, Markers, at_boot};

const PRESENT: Result<()> = Ok(());
const ABSENT: Result<()> = Err(Kind::NotFound);
const WITHOUT_ATTRIBUTES: Result<()> = Err(Kind::MissingAttribute);

struct Board {
    startup: Result<()>,
    retry: Cell<bool>,
    fault: Option<Kind>,
}

impl Board {
    fn new(startup: Result<()>, retry: bool) -> Self {
        Self {
            startup,
            retry: Cell::new(retry),
            fault: None,
        }
    }
}

impl Markers for Board {
    async fn read_startup(&self) -> Result<()> {
        self.startup
    }

    async fn remove_retry(&self) -> Result<()> {
        match self.retry.replace(false) {
            true => Ok(()),
            false => Err(Kind::NotFound),
        }
    }

    async fn create_retry(&self) -> Result<()> {
        if let Some(fault) = self.fault {
            return Err(fault);
        }
        self.retry.set(true);
        Ok(())
    }
}

#[test]
fn each_marker_state_has_one_result() {
    let unreadable = Err(Kind::InputOutput);
    // Markers before the boot, result, retry marker after the boot.
    let cases = [
        (ABSENT, false, Boot::Start, false),
        (ABSENT, true, Boot::Start, true),
        (PRESENT, false, Boot::Retry, true),
        (PRESENT, true, Boot::StayOff, false),
        (WITHOUT_ATTRIBUTES, false, Boot::Retry, true),
        (WITHOUT_ATTRIBUTES, true, Boot::StayOff, false),
        (
            unreadable,
            false,
            Boot::Unreadable(Kind::InputOutput),
            false,
        ),
        (unreadable, true, Boot::Unreadable(Kind::InputOutput), true),
    ];
    for (startup, retry, result, retry_after) in cases {
        let board = Board::new(startup, retry);
        assert_eq!(block_on(at_boot(&board)), result, "{startup:?} {retry}");
        assert_eq!(board.retry.get(), retry_after, "{startup:?} {retry}");
    }
}

#[test]
fn interrupted_startups_never_keep_the_radio_off_for_two_boots() {
    let board = Board::new(PRESENT, false);
    for result in [Boot::Retry, Boot::StayOff, Boot::Retry, Boot::StayOff] {
        assert_eq!(block_on(at_boot(&board)), result);
    }
}

#[test]
fn a_retry_that_cannot_be_recorded_does_not_start() {
    let mut board = Board::new(PRESENT, false);
    board.fault = Some(Kind::NoSpace);
    assert_eq!(block_on(at_boot(&board)), Boot::StayOff);
}
