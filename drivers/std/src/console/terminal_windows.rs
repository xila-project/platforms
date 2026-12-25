//! The console mode of Windows, which has the role of `termios`.

use crate::io::map_error;
use file_system::{
    ControlCommand, ControlCommandIdentifier,
    character_device::{GET_TERMINAL_ATTRIBUTES, SET_TERMINAL_ATTRIBUTES, TerminalAttributes},
};
use io_error::{Kind, Result};
use shared::AnyByLayout;
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    ptr::null,
    sync::{
        Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::{
        Console::{
            CONSOLE_MODE, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
            ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, FOCUS_EVENT,
            GetConsoleMode, GetStdHandle, INPUT_RECORD, KEY_EVENT, PeekConsoleInputW,
            ReadConsoleInputW, ReadConsoleW, STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
            SetConsoleMode, WriteConsoleInputW,
        },
        Threading::{INFINITE, WaitForSingleObject},
    },
};

/// The input mode from before the first change.
static ORIGINAL_MODE: OnceLock<CONSOLE_MODE> = OnceLock::new();

/// The output mode from before the first change. It belongs to the console, so
/// the shell that started this program also uses it.
static ORIGINAL_OUTPUT_MODE: OnceLock<CONSOLE_MODE> = OnceLock::new();

/// The program canceled the hidden line that a prompt reads.
static CANCELED: AtomicBool = AtomicBool::new(false);

/// Input that the last read did not give.
struct Pending {
    /// Bytes of a line that did not fit in the buffer of the reader.
    bytes: VecDeque<u8>,
    /// The first half of a character in UTF-16.
    first_half: Option<u16>,
}

static PENDING: Mutex<Pending> = Mutex::new(Pending {
    bytes: VecDeque::new(),
    first_half: None,
});

fn handle(identifier: STD_HANDLE) -> HANDLE {
    // SAFETY: The function accepts each value, and the process owns the handle.
    unsafe { GetStdHandle(identifier) }
}

/// Returns `None` if the handle is not a console.
fn mode(handle: HANDLE) -> Option<CONSOLE_MODE> {
    let mut mode = 0;
    // SAFETY: The pointer can receive the mode. A bad handle only gives an error.
    (unsafe { GetConsoleMode(handle, &mut mode) } != 0).then_some(mode)
}

/// Makes the console process the escape sequences of the shell. Older consoles
/// print them as text by default.
pub(super) fn enable_escape_sequences() {
    let output = handle(STD_OUTPUT_HANDLE);
    if let Some(mode) = mode(output) {
        ORIGINAL_OUTPUT_MODE.get_or_init(|| mode);
        // SAFETY: The handle is a console. Without this mode, only the display is worse.
        unsafe { SetConsoleMode(output, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) };
    }
}

pub(super) fn restore_original() {
    if let Some(mode) = ORIGINAL_MODE.get() {
        // SAFETY: The handle was a console when the mode was read.
        unsafe { SetConsoleMode(handle(STD_INPUT_HANDLE), *mode) };
    }
    if let Some(mode) = ORIGINAL_OUTPUT_MODE.get() {
        // SAFETY: As above.
        unsafe { SetConsoleMode(handle(STD_OUTPUT_HANDLE), *mode) };
    }
}

pub(super) fn control(
    command: ControlCommandIdentifier,
    input: &AnyByLayout,
    output: &mut AnyByLayout,
) -> Result<()> {
    let current = mode(handle(STD_INPUT_HANDLE)).ok_or(Kind::Unsupported)?;
    match command {
        GET_TERMINAL_ATTRIBUTES::IDENTIFIER => {
            *GET_TERMINAL_ATTRIBUTES::cast_output(output)? = attributes(current);
            Ok(())
        }
        SET_TERMINAL_ATTRIBUTES::IDENTIFIER => {
            let requested = *SET_TERMINAL_ATTRIBUTES::cast_input(input)?;
            if !requested.has_only_known_flags() {
                return Err(Kind::InvalidArgument);
            }
            let original = *ORIGINAL_MODE.get_or_init(|| current);
            // A cancel is only for the prompt that hid its input.
            CANCELED.store(false, Ordering::Release);
            // SAFETY: The handle is a console.
            if unsafe {
                SetConsoleMode(
                    handle(STD_INPUT_HANDLE),
                    requested_mode(original, requested),
                )
            } == 0
            {
                return Err(map_error(io::Error::last_os_error()));
            }
            Ok(())
        }
        _ => Err(Kind::Unsupported),
    }
}

fn attributes(mode: CONSOLE_MODE) -> TerminalAttributes {
    TerminalAttributes::RAW
        .with_echo(mode & ENABLE_ECHO_INPUT != 0)
        .with_canonical(mode & ENABLE_LINE_INPUT != 0)
}

fn requested_mode(original: CONSOLE_MODE, requested: TerminalAttributes) -> CONSOLE_MODE {
    if requested == attributes(original) {
        return original;
    }
    if !requested.is_canonical() {
        // The keys arrive as the bytes that a terminal sends. Windows refuses
        // echo without lines, and the shell writes its own echo.
        return original & !(ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT)
            | ENABLE_VIRTUAL_TERMINAL_INPUT;
    }
    let mode = original & !ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT;
    if requested.is_echo_enabled() {
        mode | ENABLE_ECHO_INPUT
    } else {
        mode
    }
}

/// Reads the console, or the pipe or file that replaces it.
pub(super) fn read_host(chunk: &mut [u8]) -> io::Result<usize> {
    let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
    while pending.bytes.is_empty() {
        let input = handle(STD_INPUT_HANDLE);
        if mode(input).is_none() {
            return io::stdin().read(chunk);
        }
        if wait_for_key(input) == Input::Canceled {
            end_hidden_line();
            return Ok(0);
        }
        let line_mode = mode(input).unwrap_or_default();
        let mut units = [0u16; 4096];
        let mut count = 0;
        // SAFETY: The pointer and the length describe `units`.
        let read = unsafe {
            ReadConsoleW(
                input,
                units.as_mut_ptr().cast(),
                units.len() as u32,
                &mut count,
                null(),
            )
        };
        if read == 0 {
            return Err(io::Error::last_os_error());
        }
        if count == 0 {
            // Control+C ended the read. The handler of the program has the event.
            if is_hidden_line(line_mode) {
                continue;
            }
            return Err(io::ErrorKind::Interrupted.into());
        }
        let text = decode(&units[..count as usize], &mut pending.first_half);
        if line_mode & ENABLE_LINE_INPUT == 0 {
            pending.bytes.extend(text.as_bytes());
        } else {
            if is_hidden_line(line_mode) {
                end_hidden_line();
            }
            // Control+Z at the start of a line is the end of file of Windows.
            if text.starts_with('\u{1a}') {
                return Ok(0);
            }
            pending.bytes.extend(text.replace("\r\n", "\n").as_bytes());
        }
    }
    let count = chunk.len().min(pending.bytes.len());
    for (target, byte) in chunk.iter_mut().zip(pending.bytes.drain(..count)) {
        *target = byte;
    }
    Ok(count)
}

/// Decodes the text of one read. A read can end between the two halves of a
/// character: `first_half` keeps the first one for the next read.
fn decode(units: &[u16], first_half: &mut Option<u16>) -> String {
    let mut text: Vec<u16> = first_half.take().into_iter().collect();
    text.extend(units);
    if let Some(0xd800..=0xdbff) = text.last() {
        *first_half = text.pop();
    }
    String::from_utf16_lossy(&text)
}

fn is_hidden_line(mode: CONSOLE_MODE) -> bool {
    mode & (ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT) == ENABLE_LINE_INPUT
}

/// Hidden input also hides the line break of the Enter key.
fn end_hidden_line() {
    let _ = io::stdout().write_all(b"\n");
    let _ = io::stdout().flush();
}

/// Cancels the hidden line that a prompt reads: the read gives zero bytes, as on
/// Unix (decision 0059). Returns `false` if the input is not hidden.
pub(super) fn cancel_hidden_input() -> bool {
    let input = handle(STD_INPUT_HANDLE);
    if !mode(input).is_some_and(is_hidden_line) {
        return false;
    }
    CANCELED.store(true, Ordering::Release);
    // This event gives no input. It only wakes the reader.
    let record = INPUT_RECORD {
        EventType: FOCUS_EVENT as u16,
        ..Default::default()
    };
    let mut count = 0;
    // SAFETY: The handle is a console, and the pointers describe one record.
    unsafe { WriteConsoleInputW(input, &record, 1, &mut count) };
    true
}

#[derive(PartialEq)]
enum Input {
    Key,
    Canceled,
}

/// Waits for a key that gives a character, and removes the other events.
///
/// A console read keeps the mode that it had at its start. So the read starts
/// only when there is input, as on Unix. The console also reports the release
/// of a key and a change of the focus, which give no input.
fn wait_for_key(input: HANDLE) -> Input {
    /// The Alt key. Its release gives the character of a number typed with it.
    const VK_MENU: u16 = 0x12;

    loop {
        let mut record = INPUT_RECORD::default();
        let mut count = 0;
        // SAFETY: The handle is a console, and the pointers can receive one
        // record and its count. `KeyEvent` is the active field of a key event.
        unsafe {
            WaitForSingleObject(input, INFINITE);
            if CANCELED.swap(false, Ordering::AcqRel) {
                return Input::Canceled;
            }
            if PeekConsoleInputW(input, &mut record, 1, &mut count) == 0 {
                return Input::Key;
            }
            if count == 0 {
                continue;
            }
            if u32::from(record.EventType) == KEY_EVENT {
                let key = record.Event.KeyEvent;
                if (key.bKeyDown != 0 || key.wVirtualKeyCode == VK_MENU)
                    && key.uChar.UnicodeChar != 0
                {
                    return Input::Key;
                }
            }
            ReadConsoleInputW(input, &mut record, 1, &mut count);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST_MODE: CONSOLE_MODE =
        ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT | 0x80;

    #[test]
    fn a_hidden_line_keeps_the_line_mode_without_echo() {
        let requested = attributes(HOST_MODE).with_echo(false);
        let mode = requested_mode(HOST_MODE, requested);
        assert_eq!(attributes(mode), requested);
        assert_ne!(mode & ENABLE_PROCESSED_INPUT, 0);
        assert!(is_hidden_line(mode));
        assert!(!is_hidden_line(HOST_MODE));
    }

    #[test]
    fn a_character_between_two_reads_stays_complete() {
        let units: Vec<u16> = "a\u{1f600}b".encode_utf16().collect();
        let mut first_half = None;
        assert_eq!(decode(&units[..2], &mut first_half), "a");
        assert_eq!(decode(&units[2..], &mut first_half), "\u{1f600}b");
        assert_eq!(first_half, None);
    }

    #[test]
    fn raw_input_gives_each_key_to_the_program() {
        let mode = requested_mode(HOST_MODE, TerminalAttributes::RAW);
        assert_eq!(attributes(mode), TerminalAttributes::RAW);
        assert_eq!(mode & ENABLE_PROCESSED_INPUT, 0);
        assert_ne!(mode & ENABLE_VIRTUAL_TERMINAL_INPUT, 0);
    }

    #[test]
    fn the_original_attributes_give_the_original_mode() {
        assert_eq!(requested_mode(HOST_MODE, attributes(HOST_MODE)), HOST_MODE);
    }
}
