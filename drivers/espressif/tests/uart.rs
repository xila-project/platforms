#[path = "../src/peripherals/uart/logic.rs"]
mod logic;

use std::{
    cell::{Cell, RefCell},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Wake, Waker},
};

use logic::{Transmitter, needs_apply, poll_drain};
use peripherals::uart::{Config, Error};

#[derive(Clone, Copy, PartialEq)]
enum State {
    /// Bytes are in the FIFO.
    Queued,
    /// The FIFO is empty and the last frame is in the shift register.
    Shifting,
    Idle,
}

/// A transmitter that goes to the next state after each arm of its interrupt.
struct Fake {
    state: Cell<State>,
    after_arm: State,
    armed: RefCell<Vec<Waker>>,
}

impl Fake {
    fn new(state: State, after_arm: State) -> Self {
        Self {
            state: Cell::new(state),
            after_arm,
            armed: RefCell::new(Vec::new()),
        }
    }
}

impl Transmitter for Fake {
    fn is_idle(&self) -> bool {
        self.state.get() == State::Idle
    }

    fn has_queued_bytes(&self) -> bool {
        self.state.get() == State::Queued
    }

    fn wake_when_empty(&self, waker: &Waker) {
        self.armed.borrow_mut().push(waker.clone());
        self.state.set(self.after_arm);
    }
}

#[derive(Default)]
struct Count(AtomicUsize);

impl Wake for Count {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// Poll the drain one time: the result, the arms and the immediate wakes.
fn drain(transmitter: &Fake) -> (Poll<()>, usize, usize) {
    let count = Arc::new(Count::default());
    let waker = Waker::from(count.clone());
    let result = poll_drain(transmitter, &mut Context::from_waker(&waker));
    let armed = transmitter.armed.borrow().len();
    (result, armed, count.0.load(Ordering::SeqCst))
}

#[test]
fn an_idle_transmitter_is_drained() {
    let transmitter = Fake::new(State::Idle, State::Idle);
    assert_eq!(drain(&transmitter), (Poll::Ready(()), 0, 0));
}

#[test]
fn queued_bytes_wait_for_the_interrupt() {
    let transmitter = Fake::new(State::Queued, State::Queued);
    assert_eq!(drain(&transmitter), (Poll::Pending, 1, 0));
}

#[test]
fn a_fifo_that_empties_while_the_interrupt_arms_does_not_stall() {
    // Idle: the event can be gone before the arm, so the result is immediate.
    let transmitter = Fake::new(State::Queued, State::Idle);
    assert_eq!(drain(&transmitter), (Poll::Ready(()), 1, 0));
    // The last frame still shifts out: poll again at once.
    let transmitter = Fake::new(State::Queued, State::Shifting);
    assert_eq!(drain(&transmitter), (Poll::Pending, 1, 1));
}

#[test]
fn the_last_frame_polls_again_without_an_interrupt() {
    let transmitter = Fake::new(State::Shifting, State::Shifting);
    assert_eq!(drain(&transmitter), (Poll::Pending, 0, 1));
}

#[test]
fn an_unchanged_configuration_is_accepted_while_bytes_are_queued() {
    let current = Config::default();
    let busy = Fake::new(State::Queued, State::Queued);
    assert_eq!(needs_apply(&current, &current, &busy), Ok(false));
}

#[test]
fn a_new_configuration_waits_for_an_idle_transmitter() {
    let current = Config::default();
    let requested = Config {
        baud_rate: current.baud_rate / 2,
        ..current
    };
    for state in [State::Queued, State::Shifting] {
        let busy = Fake::new(state, state);
        assert_eq!(
            needs_apply(&current, &requested, &busy),
            Err(Error::WouldBlock)
        );
    }
    let idle = Fake::new(State::Idle, State::Idle);
    assert_eq!(needs_apply(&current, &requested, &idle), Ok(true));
}
