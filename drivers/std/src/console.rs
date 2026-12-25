use crate::io::map_error;
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size, character_device::IS_A_TERMINAL,
};
use shared::AnyByLayout;
use std::{
    collections::VecDeque,
    io::{self, IsTerminal, Write, stderr, stdin, stdout},
    sync::{Condvar, Mutex, OnceLock},
    task::Waker,
};

#[cfg(unix)]
mod terminal;
#[cfg(windows)]
#[path = "console/terminal_windows.rs"]
mod terminal;

#[cfg(feature = "terminal-interrupt")]
pub static INTERRUPT: drivers_shared::devices::TerminalInterrupt =
    drivers_shared::devices::TerminalInterrupt::new();

/// Restores the host terminal settings that the standard input device found
/// before its first change. Does nothing if the device changed nothing.
///
/// On Unix, this function is async-signal-safe: it takes no lock, allocates
/// nothing and calls only `tcsetattr`. Call it before an exit path that skips the
/// normal restore, for example `_exit` in a signal handler or a panic hook.
pub fn restore_terminal() {
    terminal::restore_original();
}

/// Makes the host console process escape sequences. Only Windows needs this.
/// Call it one time, at the start of the program.
pub fn enable_escape_sequences() {
    #[cfg(windows)]
    terminal::enable_escape_sequences();
}

/// Cancels the hidden line that a prompt reads. Call it from the console handler
/// for Control+C. Returns `false` if the input is not hidden.
#[cfg(windows)]
pub fn cancel_hidden_input() -> bool {
    terminal::cancel_hidden_input()
}

/// Restores the host terminal settings with [`restore_terminal`] before the
/// previous panic hook runs.
pub fn install_terminal_restore_hook() {
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |information| {
        restore_terminal();
        previous_hook(information);
    }));
}

/// A key that ends a line of hidden input.
#[cfg_attr(not(unix), expect(dead_code))]
enum HiddenKey {
    /// The host interrupt key, usually Ctrl+C.
    Cancel,
    /// The host end-of-file key, usually Ctrl+D.
    EndOfInput,
}

/// Host standard input bytes buffered ahead of Xila readers.
const INPUT_CAPACITY: usize = 4096;

#[derive(Default)]
struct Input {
    buffer: VecDeque<u8>,
    end: bool,
    /// The next read returns zero bytes once: a key ended hidden input, or the
    /// terminal reported an end of file.
    end_line: bool,
    /// Buffered bytes that come before the pending zero-length read. The host
    /// thread can read past it to find Control+C.
    #[cfg(feature = "terminal-interrupt")]
    before_end_line: usize,
    error: Option<io::ErrorKind>,
    waker: Option<Waker>,
}

impl Input {
    fn end_line(&mut self) {
        #[cfg(feature = "terminal-interrupt")]
        {
            // A second end of file keeps the first position. A cancelled line
            // leaves no byte in front of it.
            let before = if self.end_line {
                self.before_end_line
            } else {
                usize::MAX
            };
            self.before_end_line = before.min(self.buffer.len());
        }
        self.end_line = true;
    }
}

/// Blocking host reads happen on a dedicated thread so a reader waiting for a
/// line never stalls the executor thread (and every other task with it), e.g.
/// while a shutdown request is being processed.
struct InputReader {
    input: Mutex<Input>,
    space: Condvar,
}

impl InputReader {
    fn get() -> &'static Self {
        static READER: OnceLock<&'static InputReader> = OnceLock::new();
        READER.get_or_init(|| {
            let reader: &'static Self = Box::leak(Box::new(Self {
                input: Mutex::new(Input::default()),
                space: Condvar::new(),
            }));
            if let Err(error) = std::thread::Builder::new()
                .name("xila-stdin".into())
                .spawn(move || reader.run())
            {
                reader.lock().error = Some(error.kind());
            }
            reader
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Input> {
        self.input
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    // Selection or a return to canonical mode can activate interrupts
    // while the host thread waits for room.
    #[cfg(all(unix, feature = "terminal-interrupt"))]
    fn notify_change() {
        let reader = Self::get();
        let _guard = reader.lock();
        reader.space.notify_one();
    }

    fn run(&self) {
        let mut chunk = [0u8; 256];
        loop {
            {
                let mut input = self.lock();
                // Wait for the reader of a pending end of line too. A terminal
                // that hung up reports an end of file at once, again and again.
                while input.buffer.len() >= INPUT_CAPACITY || input.end_line {
                    #[cfg(feature = "terminal-interrupt")]
                    if INTERRUPT.active() {
                        let (guard, timeout) = self
                            .space
                            .wait_timeout(input, std::time::Duration::from_millis(200))
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        input = guard;
                        if timeout.timed_out() && INTERRUPT.active() {
                            break;
                        }
                        continue;
                    }
                    input = self
                        .space
                        .wait(input)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
            }
            let result = read_host(&mut chunk);
            #[cfg(unix)]
            let hidden_key = result.as_ref().ok().and_then(|&count| {
                use std::os::fd::AsFd;
                terminal::hidden_key(stdin().as_fd(), &chunk[..count])
            });
            #[cfg(not(unix))]
            let hidden_key: Option<HiddenKey> = None;
            let mut input = self.lock();
            #[cfg(feature = "terminal-interrupt")]
            if let Ok(count) = result
                && let Some(rest) = INTERRUPT.defer(&chunk[..count])
            {
                input.buffer.clear();
                // As on a host terminal, an interrupt also drops a pending
                // end of file.
                input.end_line = false;
                input.buffer.extend(rest);
                let reader = input.waker.take();
                drop(input);
                INTERRUPT.deliver();
                if let Some(reader) = reader {
                    reader.wake();
                }
                continue;
            }
            match result {
                // On a terminal, an end of file applies to one read only.
                Ok(0) if stdin().is_terminal() => input.end_line(),
                Ok(0) => input.end = true,
                Ok(count) => match hidden_key {
                    None => {
                        #[cfg(feature = "terminal-interrupt")]
                        // Only discard a chunk after a full queue timed out.
                        // A partial chunk can end in a newline the reader needs.
                        if input.buffer.len() >= INPUT_CAPACITY && INTERRUPT.active() {
                            continue;
                        }
                        input.buffer.extend(&chunk[..count]);
                    }
                    // Drop every byte of the cancelled line.
                    Some(HiddenKey::Cancel) => {
                        input.buffer.clear();
                        input.end_line();
                    }
                    Some(HiddenKey::EndOfInput) if count == 1 => input.end_line(),
                    // As in an ordinary line, the key sends the bytes before it.
                    Some(HiddenKey::EndOfInput) => input.buffer.extend(&chunk[..count - 1]),
                },
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => input.error = Some(error.kind()),
            }
            let finished = input.end || input.error.is_some();
            if let Some(waker) = input.waker.take() {
                waker.wake();
            }
            if finished {
                return;
            }
        }
    }

    fn poll_read(
        &self,
        cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
    ) -> core::task::Poll<io_error::Result<usize>> {
        if buffer.is_empty() {
            return core::task::Poll::Ready(Ok(0));
        }
        let mut input = self.lock();
        #[cfg(feature = "terminal-interrupt")]
        if INTERRUPT.take_cancelled() {
            return core::task::Poll::Ready(Ok(0));
        }
        #[cfg(feature = "terminal-interrupt")]
        if input.end_line && input.before_end_line == 0 {
            input.end_line = false;
            self.space.notify_one();
            return core::task::Poll::Ready(Ok(0));
        }
        if !input.buffer.is_empty() {
            let count = buffer.len().min(input.buffer.len());
            #[cfg(feature = "terminal-interrupt")]
            let count = if input.end_line {
                let count = count.min(input.before_end_line);
                input.before_end_line -= count;
                count
            } else {
                count
            };
            for (target, byte) in buffer.iter_mut().zip(input.buffer.drain(..count)) {
                *target = byte;
            }
            self.space.notify_one();
            return core::task::Poll::Ready(Ok(count));
        }
        if core::mem::take(&mut input.end_line) {
            self.space.notify_one();
            return core::task::Poll::Ready(Ok(0));
        }
        if let Some(kind) = input.error {
            return core::task::Poll::Ready(Err(map_error(kind.into())));
        }
        if input.end {
            return core::task::Poll::Ready(Ok(0));
        }
        input.waker = Some(cx.waker().clone());
        core::task::Poll::Pending
    }
}

/// Waits for host input, then reads it.
///
/// Linux keeps the mode that the terminal had when a read started. A read that
/// started in raw mode gets no end of file after a change to canonical mode. So
/// the read starts only when input is ready.
#[cfg(unix)]
fn read_host(chunk: &mut [u8]) -> io::Result<usize> {
    let mut descriptor = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    // A signal interrupts `poll` before input is ready: wait again. Another
    // failure only makes the read below wait for the input.
    // SAFETY: The pointer refers to one initialized pollfd.
    while unsafe { libc::poll(&mut descriptor, 1, -1) } < 0
        && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
    {}
    // `std::io::Stdin` has a buffer, which `poll` cannot see.
    // SAFETY: The pointer and the length describe `chunk`.
    let count = unsafe { libc::read(libc::STDIN_FILENO, chunk.as_mut_ptr().cast(), chunk.len()) };
    usize::try_from(count).map_err(|_| io::Error::last_os_error())
}

#[cfg(windows)]
use terminal::read_host;

pub struct StandardInDevice;

impl DirectBaseOperations for StandardInDevice {
    /// Returns `Pending` (registering the waker) until host input arrives;
    /// synchronous adapters therefore see `WouldBlock` instead of blocking.
    fn read(
        &self,
        cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        InputReader::get().poll_read(cx, buffer)
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        _: &[u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Err(io_error::Kind::Unsupported))
    }

    fn flush(&self, _cx: &mut core::task::Context<'_>) -> core::task::Poll<io_error::Result<()>> {
        file_system::ready(|| Ok(()))
    }

    fn control(
        &self,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        _input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> core::task::Poll<io_error::Result<()>> {
        file_system::ready(|| {
            if command == IS_A_TERMINAL::IDENTIFIER {
                return terminal_status(command, output, stdin());
            }
            #[cfg(unix)]
            {
                use std::os::fd::AsFd;
                #[cfg(feature = "terminal-interrupt")]
                if command == file_system::character_device::SET_FOREGROUND_TASK::IDENTIFIER {
                    let generation =
                        *file_system::character_device::SET_FOREGROUND_TASK::cast_input(_input)?;
                    terminal::select(stdin().as_fd(), _cx, generation)?;
                    InputReader::notify_change();
                    return Ok(());
                }
                terminal::control(stdin().as_fd(), command, _input, output)?;
                #[cfg(feature = "terminal-interrupt")]
                if command == file_system::character_device::SET_TERMINAL_ATTRIBUTES::IDENTIFIER
                    && INTERRUPT.selected()
                {
                    InputReader::notify_change();
                }
                Ok(())
            }
            #[cfg(windows)]
            terminal::control(command, _input, output)
        })
    }
}

impl MountOperations for StandardInDevice {}

impl DirectCharacterDevice for StandardInDevice {}

pub struct StandardOutDevice;

impl DirectBaseOperations for StandardOutDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        _: &mut [u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Err(io_error::Kind::Unsupported))
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &[u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Ok(stdout().write(buffer).map_err(map_error)? as _))
    }

    fn flush(&self, _cx: &mut core::task::Context<'_>) -> core::task::Poll<io_error::Result<()>> {
        file_system::ready(|| stdout().flush().map_err(map_error))
    }

    fn control(
        &self,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        _: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> core::task::Poll<io_error::Result<()>> {
        file_system::ready(|| terminal_status(command, output, stdout()))
    }
}

impl MountOperations for StandardOutDevice {}

impl DirectCharacterDevice for StandardOutDevice {}

pub struct StandardErrorDevice;

impl DirectBaseOperations for StandardErrorDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        _: &mut [u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Err(io_error::Kind::Unsupported))
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &[u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Ok(stderr().write(buffer).map_err(map_error)? as _))
    }

    fn flush(&self, _cx: &mut core::task::Context<'_>) -> core::task::Poll<io_error::Result<()>> {
        file_system::ready(|| stderr().flush().map_err(map_error))
    }

    fn control(
        &self,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        _: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> core::task::Poll<io_error::Result<()>> {
        file_system::ready(|| terminal_status(command, output, stderr()))
    }
}

impl MountOperations for StandardErrorDevice {}

impl DirectCharacterDevice for StandardErrorDevice {}

fn terminal_status(
    command: ControlCommandIdentifier,
    output: &mut AnyByLayout,
    stream: impl IsTerminal,
) -> io_error::Result<()> {
    match command {
        IS_A_TERMINAL::IDENTIFIER => {
            let output: &mut u8 = IS_A_TERMINAL::cast_output(output)?;
            *output = u8::from(stream.is_terminal());

            Ok(())
        }
        _ => Err(io_error::Kind::Unsupported),
    }
}
