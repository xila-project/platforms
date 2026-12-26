//! Linux host UART lower half backed by a serial device and `termios`.
//!
//! Uses `rustix`'s `termios` API (`TCGETS2` / `TCSETS2` on Linux) with no
//! external system library. A waiter thread polls the non-blocking descriptor
//! so pending waits never block the executor. `open` sets `TIOCEXCL` for
//! exclusive access (processes with `CAP_SYS_ADMIN` are not blocked) and `Drop`
//! clears it with `TIOCNXCL`.
//!
//! `TIOCGICOUNT` deltas report overrun, framing, break and parity errors one
//! per read; `flush_rx` clears queued input and resets the baseline; `flush_tx`
//! discards queued output and wakes transmit waiters. `poll_drain` and
//! `configure` check `TIOCOUTQ`, then `TIOCSERGETLSR` (`TIOCSER_TEMT`) every
//! 1 ms without calling `tcdrain`; drivers returning `ENOTTY` or `EINVAL` for
//! `TIOCSERGETLSR` fall back to `TIOCOUTQ`, which omits bytes still in a
//! hardware FIFO or shift register.
//!
//! On read, `Ok(0)` after a hangup or unplug is mapped to `Error::Io`, and a
//! failed waiter thread marks the endpoint failed until restart
//! (platforms#808). `Drop` stops
//! the waiter thread, discards queued output with `tcflush(OFlush)` so closing
//! does not wait up to `closing_wait` (30 s by default), restores the original
//! `termios` settings, and clears `TIOCEXCL`. The native example does not drop
//! virtual file system nodes at exit, so it does not restore port settings.

use core::task::{Context, Poll, Waker};
use embedded_io::ErrorType;
pub use peripherals::uart::Config;
use peripherals::uart::{
    Capabilities, DataBits, Error, FlowControl, Parity, StopBits, UartControl,
};
use rustix::event::{self, PollFd, PollFlags, Timespec};
use rustix::fs::{self, Mode, OFlags};
use rustix::io::{self, Errno};
use rustix::pipe::{PipeFlags, pipe_with};
use rustix::termios::{
    self, ControlModes, InputModes, OptionalActions, QueueSelector, SpecialCodeIndex, Termios,
};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

/// Capabilities of the Linux `termios` backend (`B0` hangs up and is rejected).
pub const CAPABILITIES: Capabilities = Capabilities {
    min_baud_rate: 50,
    max_baud_rate: 4_000_000,
    data_five: true,
    data_six: true,
    data_seven: true,
    data_eight: true,
    stop_two: true,
    parity_even: true,
    parity_odd: true,
    rts_cts: true,
    xon_xoff: true,
};

const DRAIN_INTERVAL: Timespec = Timespec {
    tv_sec: 0,
    tv_nsec: 1_000_000,
};
const READ_WAIT: u8 = 1;
const WRITE_WAIT: u8 = 2;
const DRAIN_WAIT: u8 = 4;
const TX_MASK: u8 = WRITE_WAIT | DRAIN_WAIT;
const ERR_OVERRUN: u8 = 1;
const ERR_FRAMING: u8 = 2;
const ERR_PARITY: u8 = 4;
/// Transmitter empty bit returned by `TIOCSERGETLSR` (`<linux/serial.h>`).
const TIOCSER_TEMT: libc::c_int = 1;

#[derive(Default)]
struct Shared {
    waiting: u8,
    stop: bool,
    failed: bool,
    read_waker: Option<Waker>,
    write_waker: Option<Waker>,
}

impl Shared {
    fn set(&mut self, bit: u8, waker: Option<Waker>) {
        let mask = if bit == READ_WAIT { READ_WAIT } else { TX_MASK };
        self.waiting = (self.waiting & !mask) | if waker.is_some() { bit } else { 0 };
        *if bit == READ_WAIT {
            &mut self.read_waker
        } else {
            &mut self.write_waker
        } = waker;
    }

    fn take(&mut self, mask: u8) -> (Option<Waker>, Option<Waker>) {
        let hit = self.waiting & mask;
        self.waiting &= !mask;
        (
            (hit & READ_WAIT != 0)
                .then(|| self.read_waker.take())
                .flatten(),
            (hit & TX_MASK != 0)
                .then(|| self.write_waker.take())
                .flatten(),
        )
    }
}

/// Owned Linux serial port endpoint implementing `UartControl`.
pub struct LinuxUart {
    descriptor: Arc<OwnedFd>,
    wake_write: OwnedFd,
    shared: Arc<Mutex<Shared>>,
    waiter: Option<JoinHandle<()>>,
    original_settings: Termios,
    configuration: Config,
    counters: Option<[libc::c_int; 20]>,
    pending_errors: u8,
    nonblocking: bool,
}

impl LinuxUart {
    /// Opens the serial port at `path`, requests exclusive access, and applies `configuration`.
    pub fn open(path: impl AsRef<Path>, configuration: Config) -> std::io::Result<Self> {
        CAPABILITIES
            .check(&configuration)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidInput, error))?;
        let flags = OFlags::RDWR | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC;
        let descriptor = fs::open(path.as_ref(), flags, Mode::empty())?;
        termios::ioctl_tiocexcl(&descriptor)?;
        let original_settings = match termios::tcgetattr(&descriptor) {
            Ok(settings) => settings,
            Err(error) => {
                let _ = termios::ioctl_tiocnxcl(&descriptor);
                return Err(error.into());
            }
        };
        let (wake_read, wake_write) = match pipe_with(PipeFlags::NONBLOCK | PipeFlags::CLOEXEC) {
            Ok(pipe) => pipe,
            Err(error) => {
                let _ = termios::ioctl_tiocnxcl(&descriptor);
                return Err(error.into());
            }
        };
        if let Err(error) = apply_configuration(&descriptor, &original_settings, &configuration) {
            let _ = termios::tcsetattr(&descriptor, OptionalActions::Now, &original_settings);
            let _ = termios::ioctl_tiocnxcl(&descriptor);
            let kind = if error == Error::Io {
                std::io::ErrorKind::Other
            } else {
                std::io::ErrorKind::InvalidInput
            };
            return Err(std::io::Error::new(kind, error));
        }
        let descriptor = Arc::new(descriptor);
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (thread_fd, thread_shared) = (Arc::clone(&descriptor), Arc::clone(&shared));
        let waiter = match std::thread::Builder::new()
            .name("xila-uart".into())
            .spawn(move || waiter_loop(&thread_fd, &wake_read, &thread_shared))
        {
            Ok(waiter) => waiter,
            Err(error) => {
                let _ = termios::tcflush(&*descriptor, QueueSelector::OFlush);
                let _ = termios::tcsetattr(&*descriptor, OptionalActions::Now, &original_settings);
                let _ = termios::ioctl_tiocnxcl(&*descriptor);
                return Err(error);
            }
        };
        let counters = read_counters(&descriptor);
        Ok(Self {
            descriptor,
            wake_write,
            shared,
            waiter: Some(waiter),
            original_settings,
            configuration,
            counters,
            pending_errors: 0,
            nonblocking: false,
        })
    }

    fn poke(&self) {
        let _ = io::write(&self.wake_write, &[1]);
    }

    fn poll_wait<T>(
        &mut self,
        cx: &mut Context<'_>,
        bit: u8,
        mut op: impl FnMut(&mut Self) -> Result<T, Error>,
    ) -> Poll<Result<T, Error>> {
        match op(self) {
            Err(Error::WouldBlock) => {}
            result => return Poll::Ready(result),
        }
        {
            let mut state = lock(&self.shared);
            if state.failed {
                return Poll::Ready(Err(Error::Io));
            }
            state.set(bit, Some(cx.waker().clone()));
        }
        self.poke();
        // Check again after registration so no event is missed.
        match op(self) {
            Err(Error::WouldBlock) => Poll::Pending,
            result => {
                lock(&self.shared).set(bit, None);
                Poll::Ready(result)
            }
        }
    }

    fn try_read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if let Some(prev) = self.counters.as_mut()
            && let Some(curr) = read_counters(&self.descriptor)
        {
            self.pending_errors |= counter_errors(prev, curr);
        }
        for (bit, err) in [
            (ERR_OVERRUN, Error::Overrun),
            (ERR_FRAMING, Error::Framing),
            (ERR_PARITY, Error::ParityError),
        ] {
            if self.pending_errors & bit != 0 {
                self.pending_errors &= !bit;
                return Err(err);
            }
        }
        match map_io(|| io::read(&*self.descriptor, &mut *buffer)) {
            Ok(0) => Err(Error::Io),
            result => result,
        }
    }
}

impl Drop for LinuxUart {
    fn drop(&mut self) {
        {
            let mut s = lock(&self.shared);
            s.stop = true;
            s.take(READ_WAIT | TX_MASK);
        }
        self.poke();
        if let Some(waiter) = self.waiter.take() {
            let _ = waiter.join();
        }
        // Discard queued output so close does not block up to closing_wait.
        let _ = termios::tcflush(&*self.descriptor, QueueSelector::OFlush);
        let _ = termios::tcsetattr(
            &*self.descriptor,
            OptionalActions::Now,
            &self.original_settings,
        );
        let _ = termios::ioctl_tiocnxcl(&*self.descriptor);
    }
}

impl ErrorType for LinuxUart {
    type Error = Error;
}

impl UartControl for LinuxUart {
    fn poll_read(&mut self, cx: &mut Context<'_>, buf: &mut [u8]) -> Poll<Result<usize, Error>> {
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        self.poll_wait(cx, READ_WAIT, |u| u.try_read(buf))
    }

    fn poll_write(&mut self, cx: &mut Context<'_>, buf: &[u8]) -> Poll<Result<usize, Error>> {
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        self.poll_wait(cx, WRITE_WAIT, |u| {
            map_io(|| io::write(&*u.descriptor, buf))
        })
    }

    fn poll_drain(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Error>> {
        self.poll_wait(cx, DRAIN_WAIT, |u| {
            if is_tx_idle(&u.descriptor)? {
                Ok(())
            } else {
                Err(Error::WouldBlock)
            }
        })
    }

    fn cancel_read(&mut self) {
        lock(&self.shared).set(READ_WAIT, None);
        self.poke();
    }
    fn cancel_transmit(&mut self) {
        lock(&self.shared).set(WRITE_WAIT, None);
        self.poke();
    }
    fn capabilities(&self) -> Capabilities {
        CAPABILITIES
    }
    fn config(&self) -> Config {
        self.configuration
    }
    fn is_nonblocking(&self) -> bool {
        self.nonblocking
    }
    fn set_nonblocking(&mut self, nonblocking: bool) -> Result<(), Error> {
        self.nonblocking = nonblocking;
        Ok(())
    }

    fn configure(&mut self, configuration: Config) -> Result<(), Error> {
        CAPABILITIES.check(&configuration)?;
        if configuration == self.configuration {
            return Ok(());
        }
        if !is_tx_idle(&self.descriptor)? {
            return Err(Error::WouldBlock);
        }
        let previous = termios::tcgetattr(&*self.descriptor).map_err(|_| Error::Io)?;
        if let Err(error) = apply_configuration(&self.descriptor, &previous, &configuration) {
            let _ = termios::tcsetattr(&*self.descriptor, OptionalActions::Now, &previous);
            return Err(error);
        }
        self.configuration = configuration;
        Ok(())
    }

    fn flush_rx(&mut self) -> Result<(), Error> {
        termios::tcflush(&*self.descriptor, QueueSelector::IFlush).map_err(|_| Error::Io)?;
        self.pending_errors = 0;
        self.counters = read_counters(&self.descriptor);
        Ok(())
    }

    fn flush_tx(&mut self) -> Result<(), Error> {
        termios::tcflush(&*self.descriptor, QueueSelector::OFlush).map_err(|_| Error::Io)?;
        let wakers = lock(&self.shared).take(TX_MASK);
        self.poke();
        wake(wakers);
        Ok(())
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|p| p.into_inner())
}
fn wake((r, w): (Option<Waker>, Option<Waker>)) {
    if let Some(waker) = r {
        waker.wake();
    }
    if let Some(waker) = w {
        waker.wake();
    }
}

fn map_io(mut op: impl FnMut() -> io::Result<usize>) -> Result<usize, Error> {
    loop {
        match op() {
            Ok(n) => return Ok(n),
            Err(Errno::INTR) => continue,
            Err(e) if e == Errno::AGAIN || e == Errno::WOULDBLOCK => return Err(Error::WouldBlock),
            Err(_) => return Err(Error::Io),
        }
    }
}

fn waiter_loop(fd: &OwnedFd, wake_read: &OwnedFd, shared: &Mutex<Shared>) {
    loop {
        let (waiting, stop) = {
            let s = lock(shared);
            (s.waiting, s.stop)
        };
        if stop {
            return;
        }
        if waiting & DRAIN_WAIT != 0 && !matches!(is_tx_idle(fd), Ok(false)) {
            wake(lock(shared).take(DRAIN_WAIT));
            continue;
        }
        let mut events = PollFlags::empty();
        events.set(PollFlags::IN, waiting & READ_WAIT != 0);
        events.set(PollFlags::OUT, waiting & WRITE_WAIT != 0);
        let mut fds = [
            PollFd::new(wake_read, PollFlags::IN),
            PollFd::new(fd, events),
        ];
        let count = if events.is_empty() { 1 } else { 2 };
        let timeout = (waiting & DRAIN_WAIT != 0).then_some(&DRAIN_INTERVAL);
        match event::poll(&mut fds[..count], timeout) {
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(_) => {
                let wakers = {
                    let mut state = lock(shared);
                    state.failed = true;
                    state.take(READ_WAIT | TX_MASK)
                };
                wake(wakers);
                return;
            }
        }
        if fds[0].revents().contains(PollFlags::IN) {
            let mut scratch = [0u8; 32];
            while io::read(wake_read, &mut scratch[..]).is_ok_and(|n| n > 0) {}
        }
        if count == 2 {
            let rev = fds[1].revents();
            let ended = rev.intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL);
            let mut mask = 0;
            if rev.contains(PollFlags::IN) || ended {
                mask |= READ_WAIT;
            }
            if rev.contains(PollFlags::OUT) || ended {
                mask |= WRITE_WAIT;
            }
            if mask != 0 {
                wake(lock(shared).take(mask));
            }
        }
    }
}

fn is_tx_idle(fd: &OwnedFd) -> Result<bool, Error> {
    let mut queued: libc::c_int = 0;
    // SAFETY: `fd` is open and `queued` receives one `c_int`.
    if unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCOUTQ, &mut queued) } < 0 {
        match Errno::from_raw_os_error(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
        {
            Errno::NOTTY | Errno::INVAL | Errno::OPNOTSUPP => {}
            _ => return Err(Error::Io),
        }
    } else if queued > 0 {
        return Ok(false);
    }
    let mut status: libc::c_int = 0;
    // SAFETY: `fd` is open and `status` receives one `c_int` line status value.
    if unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCSERGETLSR, &mut status) } < 0 {
        return match Errno::from_raw_os_error(
            std::io::Error::last_os_error().raw_os_error().unwrap_or(0),
        ) {
            Errno::NOTTY | Errno::INVAL | Errno::OPNOTSUPP => Ok(true),
            _ => Err(Error::Io),
        };
    }
    Ok(status & TIOCSER_TEMT != 0)
}

fn read_counters(fd: &OwnedFd) -> Option<[libc::c_int; 20]> {
    let mut counters = [0 as libc::c_int; 20];
    // SAFETY: `fd` is open and 20 `c_int` values match `serial_icounter_struct`.
    (unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCGICOUNT, counters.as_mut_ptr()) } == 0)
        .then_some(counters)
}

/// Field offsets in Linux `struct serial_icounter_struct` (`<linux/serial.h>`).
fn counter_errors(prev: &mut [libc::c_int; 20], curr: [libc::c_int; 20]) -> u8 {
    let mut flags = 0;
    for (idx, bit) in [
        (7, ERR_OVERRUN),
        (10, ERR_OVERRUN),
        (6, ERR_FRAMING),
        (9, ERR_FRAMING),
        (8, ERR_PARITY),
    ] {
        if curr[idx] != prev[idx] {
            flags |= bit;
        }
    }
    *prev = curr;
    flags
}

fn apply_configuration(fd: &OwnedFd, base: &Termios, cfg: &Config) -> Result<(), Error> {
    const PMASK: ControlModes = ControlModes::PARENB.union(ControlModes::PARODD);
    const CMASK: ControlModes = ControlModes::CSIZE
        .union(ControlModes::CSTOPB)
        .union(PMASK)
        .union(ControlModes::CRTSCTS);
    const IMASK: InputModes = InputModes::IXON.union(InputModes::IXOFF);
    let mut control = match cfg.data_bits {
        DataBits::Five => ControlModes::CS5,
        DataBits::Six => ControlModes::CS6,
        DataBits::Seven => ControlModes::CS7,
        DataBits::Eight => ControlModes::CS8,
    } | if cfg.stop_bits == StopBits::Two {
        ControlModes::CSTOPB
    } else {
        ControlModes::empty()
    } | match cfg.parity {
        Parity::None => ControlModes::empty(),
        Parity::Even => ControlModes::PARENB,
        Parity::Odd => PMASK,
    };
    let mut input = InputModes::empty();
    match cfg.flow_control {
        FlowControl::None => {}
        FlowControl::RtsCts => control |= ControlModes::CRTSCTS,
        FlowControl::XonXoff => input |= IMASK,
    }
    let mut settings = base.clone();
    settings.make_raw();
    settings.control_modes =
        (settings.control_modes & !CMASK) | ControlModes::CREAD | ControlModes::CLOCAL | control;
    settings.input_modes = (settings.input_modes & !(IMASK | InputModes::IXANY)) | input;
    // With O_NONBLOCK, VMIN = 1 and VTIME = 0 makes read return EAGAIN without data.
    settings.special_codes[SpecialCodeIndex::VMIN] = 1;
    settings.special_codes[SpecialCodeIndex::VTIME] = 0;
    settings
        .set_speed(cfg.baud_rate)
        .map_err(|_| Error::UnsupportedBaudRate)?;
    termios::tcsetattr(fd, OptionalActions::Now, &settings).map_err(|e| {
        if e == Errno::INVAL {
            Error::UnsupportedBaudRate
        } else {
            Error::Io
        }
    })?;
    let actual = termios::tcgetattr(fd).map_err(|_| Error::Io)?;
    if !speed_matches(actual.output_speed(), cfg.baud_rate)
        || !speed_matches(actual.input_speed(), cfg.baud_rate)
    {
        return Err(Error::UnsupportedBaudRate);
    }
    for (mask, error) in [
        (ControlModes::CSIZE, Error::UnsupportedDataBits),
        (ControlModes::CSTOPB, Error::UnsupportedStopBits),
        (PMASK, Error::UnsupportedParity),
        (ControlModes::CRTSCTS, Error::UnsupportedFlowControl),
    ] {
        if actual.control_modes & mask != control & mask {
            return Err(error);
        }
    }
    if actual.input_modes & IMASK != input {
        return Err(Error::UnsupportedFlowControl);
    }
    Ok(())
}

fn speed_matches(actual: u32, requested: u32) -> bool {
    u64::from(actual).abs_diff(u64::from(requested)) * 50 <= u64::from(requested)
}

#[cfg(test)]
mod tests {
    use super::{ERR_FRAMING, ERR_OVERRUN, ERR_PARITY, counter_errors, speed_matches};

    #[test]
    fn speed_check_allows_two_percent_divisor_tolerance() {
        assert!(speed_matches(9600, 9600));
        assert!(speed_matches(9792, 9600));
        assert!(!speed_matches(9793, 9600));
        assert!(!speed_matches(115_200, 1_000_000));
    }

    #[test]
    fn counter_deltas_map_to_line_error_flags() {
        let (mut prev, mut next) = ([0; 20], [0; 20]);
        assert_eq!(counter_errors(&mut prev, next), 0);
        next[7] = 1;
        next[6] = 2;
        next[8] = 1;
        assert_eq!(
            counter_errors(&mut prev, next),
            ERR_OVERRUN | ERR_FRAMING | ERR_PARITY
        );
        next[10] = 1;
        assert_eq!(counter_errors(&mut prev, next), ERR_OVERRUN);
        next[9] = 1;
        assert_eq!(counter_errors(&mut prev, next), ERR_FRAMING);
    }
}
