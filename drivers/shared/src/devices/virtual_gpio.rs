//! Virtual GPIO controller for hosts without GPIO hardware: the native and the
//! browser targets. It mounts `/devices/gpio/pin0` to `/devices/gpio/pin3` with
//! the same upper half as a board, so a program cannot tell the two apart.
//!
//! Two virtual wires connect the lines in pairs: `pin0` to `pin1`, and `pin2`
//! to `pin3`. `pin3` is an input only, like the input-only pads of an ESP32.
//! A line reads the level that the other end of its wire drives. When nothing
//! drives the wire, the pull resistors decide (the line's own pull first), and
//! a floating wire reads low. An open-drain output drives only the low level.
//! When both ends drive, each line reads its own level.
//!
//! With the `gpio-events` feature, a watched input detects the edges that its
//! wire shows when the other end changes.

use core::cell::RefCell;

#[cfg(feature = "gpio-events")]
use core::task::{Context, Poll, Waker};

use critical_section::Mutex;
use embedded_hal::digital::{ErrorKind, ErrorType, InputPin, OutputPin, StatefulOutputPin};
use peripherals::gpio::{
    DriveMode, GpioController, InputConfig, LineCapabilities, LineId, OutputConfig, PinState, Pull,
};
#[cfg(feature = "gpio-events")]
use peripherals::gpio::{EdgeInput, Edges};

const LINE_COUNT: usize = 4;

const NAMES: [&str; LINE_COUNT] = ["pin0", "pin1", "pin2", "pin3"];

const FULL: LineCapabilities = LineCapabilities {
    input: true,
    output: true,
    pull_up: true,
    pull_down: true,
    open_drain: true,
};

const CAPABILITIES: [LineCapabilities; LINE_COUNT] = [
    FULL,
    FULL,
    FULL,
    LineCapabilities {
        input: true,
        output: false,
        pull_up: false,
        pull_down: false,
        open_drain: false,
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidLine,
    AlreadyReserved,
    Unsupported,
}

impl embedded_hal::digital::Error for Error {
    fn kind(&self) -> ErrorKind {
        ErrorKind::Other
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Free,
    Input(Pull),
    Output {
        pull: Pull,
        drive_mode: DriveMode,
        high: bool,
    },
}

impl State {
    /// The level that the line forces on its wire, if any.
    fn driven(self) -> Option<bool> {
        match self {
            Self::Output {
                drive_mode: DriveMode::PushPull,
                high,
                ..
            } => Some(high),
            Self::Output {
                drive_mode: DriveMode::OpenDrain,
                high: false,
                ..
            } => Some(false),
            _ => None,
        }
    }

    fn pull(self) -> Option<bool> {
        match self {
            Self::Input(pull) | Self::Output { pull, .. } => match pull {
                Pull::Up => Some(true),
                Pull::Down => Some(false),
                Pull::Disabled => None,
            },
            Self::Free => None,
        }
    }
}

/// Edge detection of one line.
#[cfg(feature = "gpio-events")]
struct Watch {
    edges: Option<Edges>,
    /// Level at the last change of the wires.
    level: bool,
    /// Level after a detected edge that no `poll_edge` returned yet.
    latched: Option<bool>,
    waker: Option<Waker>,
}

#[cfg(feature = "gpio-events")]
impl Watch {
    const NONE: Self = Self {
        edges: None,
        level: false,
        latched: None,
        waker: None,
    };
}

pub struct VirtualGpio {
    lines: Mutex<RefCell<[State; LINE_COUNT]>>,
    #[cfg(feature = "gpio-events")]
    watches: Mutex<RefCell<[Watch; LINE_COUNT]>>,
}

impl VirtualGpio {
    pub const fn new() -> Self {
        Self {
            lines: Mutex::new(RefCell::new([State::Free; LINE_COUNT])),
            #[cfg(feature = "gpio-events")]
            watches: Mutex::new(RefCell::new([Watch::NONE; LINE_COUNT])),
        }
    }

    fn index(line: LineId) -> Result<usize, Error> {
        let index = usize::from(line.offset());
        if index < LINE_COUNT {
            Ok(index)
        } else {
            Err(Error::InvalidLine)
        }
    }

    fn reserve(&self, index: usize, state: State) -> Result<(), Error> {
        critical_section::with(|section| {
            let mut lines = self.lines.borrow_ref_mut(section);
            if lines[index] != State::Free {
                return Err(Error::AlreadyReserved);
            }
            lines[index] = state;
            Ok(())
        })?;
        #[cfg(feature = "gpio-events")]
        self.detect();
        Ok(())
    }

    fn update(&self, index: usize, change: impl FnOnce(&mut State)) {
        critical_section::with(|section| change(&mut self.lines.borrow_ref_mut(section)[index]));
        #[cfg(feature = "gpio-events")]
        self.detect();
    }

    /// Latches the edges that the last change of the wires made, and wakes the
    /// waiters outside the critical section.
    #[cfg(feature = "gpio-events")]
    fn detect(&self) {
        let mut wakers = [const { None::<Waker> }; LINE_COUNT];
        critical_section::with(|section| {
            let levels: [bool; LINE_COUNT] = core::array::from_fn(|index| self.level(index));
            let mut watches = self.watches.borrow_ref_mut(section);
            for ((watch, level), waker) in watches.iter_mut().zip(levels).zip(&mut wakers) {
                let selected = match watch.edges {
                    Some(Edges::Rising) => level,
                    Some(Edges::Falling) => !level,
                    Some(Edges::Both) => true,
                    None => false,
                };
                if selected && watch.level != level {
                    watch.latched = Some(level);
                    *waker = watch.waker.take();
                }
                watch.level = level;
            }
        });
        for waker in wakers.into_iter().flatten() {
            waker.wake();
        }
    }

    /// The level that line `index` reads from its wire.
    fn level(&self, index: usize) -> bool {
        critical_section::with(|section| {
            let lines = self.lines.borrow_ref(section);
            let (own, other) = (lines[index], lines[index ^ 1]);
            own.driven()
                .or(other.driven())
                .or(own.pull())
                .or(other.pull())
                .unwrap_or(false)
        })
    }

    fn check_pull(capabilities: LineCapabilities, pull: Pull) -> Result<(), Error> {
        match pull {
            Pull::Up if !capabilities.pull_up => Err(Error::Unsupported),
            Pull::Down if !capabilities.pull_down => Err(Error::Unsupported),
            _ => Ok(()),
        }
    }
}

impl Default for VirtualGpio {
    fn default() -> Self {
        Self::new()
    }
}

impl GpioController for VirtualGpio {
    type Error = Error;
    type Input<'a> = VirtualInput<'a>;
    type Output<'a> = VirtualOutput<'a>;

    fn capabilities(&self, line: LineId) -> Option<LineCapabilities> {
        CAPABILITIES.get(usize::from(line.offset())).copied()
    }

    fn request_input(&self, line: LineId, config: InputConfig) -> Result<VirtualInput<'_>, Error> {
        let index = Self::index(line)?;
        Self::check_pull(CAPABILITIES[index], config.pull)?;
        self.reserve(index, State::Input(config.pull))?;
        Ok(VirtualInput {
            controller: self,
            index,
        })
    }

    fn request_output(
        &self,
        line: LineId,
        config: OutputConfig,
    ) -> Result<VirtualOutput<'_>, Error> {
        let index = Self::index(line)?;
        let capabilities = CAPABILITIES[index];
        if !capabilities.output
            || (config.drive_mode == DriveMode::OpenDrain && !capabilities.open_drain)
        {
            return Err(Error::Unsupported);
        }
        Self::check_pull(capabilities, config.pull)?;
        self.reserve(
            index,
            State::Output {
                pull: config.pull,
                drive_mode: config.drive_mode,
                high: config.initial_state == PinState::High,
            },
        )?;
        Ok(VirtualOutput {
            controller: self,
            index,
        })
    }
}

/// Input handle. Dropping it releases the line.
pub struct VirtualInput<'a> {
    controller: &'a VirtualGpio,
    index: usize,
}

/// Output handle. Dropping it releases the line.
pub struct VirtualOutput<'a> {
    controller: &'a VirtualGpio,
    index: usize,
}

impl Drop for VirtualInput<'_> {
    fn drop(&mut self) {
        #[cfg(feature = "gpio-events")]
        critical_section::with(|section| {
            self.controller.watches.borrow_ref_mut(section)[self.index] = Watch::NONE;
        });
        self.controller
            .update(self.index, |state| *state = State::Free);
    }
}

#[cfg(feature = "gpio-events")]
impl EdgeInput for VirtualInput<'_> {
    fn listen(&mut self, edges: Edges) -> Result<(), Error> {
        let level = self.controller.level(self.index);
        critical_section::with(|section| {
            self.controller.watches.borrow_ref_mut(section)[self.index] = Watch {
                edges: Some(edges),
                level,
                ..Watch::NONE
            };
        });
        Ok(())
    }

    fn poll_edge(&mut self, context: &mut Context<'_>) -> Poll<Result<PinState, Error>> {
        critical_section::with(|section| {
            let watch = &mut self.controller.watches.borrow_ref_mut(section)[self.index];
            match watch.latched.take() {
                Some(true) => Poll::Ready(Ok(PinState::High)),
                Some(false) => Poll::Ready(Ok(PinState::Low)),
                None => {
                    watch.waker = Some(context.waker().clone());
                    Poll::Pending
                }
            }
        })
    }
}

impl Drop for VirtualOutput<'_> {
    fn drop(&mut self) {
        self.controller
            .update(self.index, |state| *state = State::Free);
    }
}

impl ErrorType for VirtualInput<'_> {
    type Error = Error;
}

impl ErrorType for VirtualOutput<'_> {
    type Error = Error;
}

impl InputPin for VirtualInput<'_> {
    fn is_high(&mut self) -> Result<bool, Error> {
        Ok(self.controller.level(self.index))
    }

    fn is_low(&mut self) -> Result<bool, Error> {
        Ok(!self.controller.level(self.index))
    }
}

impl VirtualOutput<'_> {
    fn set(&mut self, level: bool) {
        self.controller.update(self.index, |state| {
            if let State::Output { high, .. } = state {
                *high = level;
            }
        });
    }

    fn requested(&self) -> bool {
        critical_section::with(|section| {
            matches!(
                self.controller.lines.borrow_ref(section)[self.index],
                State::Output { high: true, .. }
            )
        })
    }
}

impl OutputPin for VirtualOutput<'_> {
    fn set_low(&mut self) -> Result<(), Error> {
        self.set(false);
        Ok(())
    }

    fn set_high(&mut self) -> Result<(), Error> {
        self.set(true);
        Ok(())
    }
}

impl StatefulOutputPin for VirtualOutput<'_> {
    fn is_set_high(&mut self) -> Result<bool, Error> {
        Ok(self.requested())
    }

    fn is_set_low(&mut self) -> Result<bool, Error> {
        Ok(!self.requested())
    }
}

static CONTROLLER: VirtualGpio = VirtualGpio::new();

/// Mounts the four virtual lines at `/devices/gpio/pin<number>`.
pub async fn mount(
    virtual_file_system: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
) -> io_error::Result<()> {
    for (offset, name) in (0..).zip(NAMES) {
        drivers_peripherals::gpio::mount_gpio(
            virtual_file_system,
            task,
            name,
            &CONTROLLER,
            LineId::new(offset),
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(drive_mode: DriveMode, high: bool) -> OutputConfig {
        let state = if high { PinState::High } else { PinState::Low };
        OutputConfig::new(Pull::Disabled, drive_mode, state)
    }

    #[test]
    fn an_output_drives_the_other_end_of_its_wire() {
        let gpio = VirtualGpio::new();
        let mut driver = gpio
            .request_output(LineId::new(2), output(DriveMode::PushPull, true))
            .unwrap();
        let mut reader = gpio
            .request_input(LineId::new(3), InputConfig::default())
            .unwrap();
        assert!(reader.is_high().unwrap());
        driver.set_low().unwrap();
        assert!(reader.is_low().unwrap());
        // The other wire stays independent.
        let mut other = gpio
            .request_input(LineId::new(1), InputConfig::new(Pull::Up))
            .unwrap();
        assert!(other.is_high().unwrap());
    }

    #[test]
    fn a_released_open_drain_output_lets_the_pull_up_win() {
        let gpio = VirtualGpio::new();
        let mut driver = gpio
            .request_output(LineId::new(0), output(DriveMode::OpenDrain, false))
            .unwrap();
        let mut reader = gpio
            .request_input(LineId::new(1), InputConfig::new(Pull::Up))
            .unwrap();
        assert!(reader.is_low().unwrap());
        driver.set_high().unwrap();
        assert!(reader.is_high().unwrap());
        assert!(driver.is_set_high().unwrap());
    }

    #[test]
    fn a_floating_wire_reads_low_and_dropping_releases_the_line() {
        let gpio = VirtualGpio::new();
        let mut reader = gpio
            .request_input(LineId::new(1), InputConfig::default())
            .unwrap();
        assert!(reader.is_low().unwrap());
        assert_eq!(
            gpio.request_input(LineId::new(1), InputConfig::default())
                .err(),
            Some(Error::AlreadyReserved)
        );
        drop(reader);
        assert!(
            gpio.request_input(LineId::new(1), InputConfig::default())
                .is_ok()
        );
    }

    #[test]
    #[cfg(feature = "gpio-events")]
    fn a_watched_input_latches_the_edges_of_the_other_end() {
        let gpio = VirtualGpio::new();
        let mut reader = gpio
            .request_input(LineId::new(1), InputConfig::default())
            .unwrap();
        reader.listen(Edges::Rising).unwrap();
        let context = &mut Context::from_waker(Waker::noop());
        assert!(reader.poll_edge(context).is_pending());

        let mut driver = gpio
            .request_output(LineId::new(0), output(DriveMode::PushPull, false))
            .unwrap();
        assert!(reader.poll_edge(context).is_pending());
        driver.set_high().unwrap();
        driver.set_low().unwrap();
        assert_eq!(reader.poll_edge(context), Poll::Ready(Ok(PinState::High)));
        assert!(reader.poll_edge(context).is_pending());
    }

    #[test]
    fn the_input_only_line_refuses_outputs_and_pulls() {
        let gpio = VirtualGpio::new();
        let line = LineId::new(3);
        assert_eq!(
            gpio.request_output(line, output(DriveMode::PushPull, false))
                .err(),
            Some(Error::Unsupported)
        );
        assert_eq!(
            gpio.request_input(line, InputConfig::new(Pull::Down)).err(),
            Some(Error::Unsupported)
        );
        assert_eq!(
            gpio.request_input(LineId::new(4), InputConfig::default())
                .err(),
            Some(Error::InvalidLine)
        );
    }
}
