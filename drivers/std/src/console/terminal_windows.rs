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
    sync::{Mutex, OnceLock, PoisonError},
};
use windows_sys::Win32::{
    Foundation::HANDLE,
    System::{
        Console::{
            CONSOLE_MODE, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
            ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode,
            GetStdHandle, INPUT_RECORD, KEY_EVENT, PeekConsoleInputW, ReadConsoleInputW,
            ReadConsoleW, STD_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode,
        },
        Threading::{INFINITE, WaitForSingleObject},
    },
};

/// The input mode from before the first change.
static ORIGINAL_MODE: OnceLock<CONSOLE_MODE> = OnceLock::new();

/// Bytes of a line that did not fit in the buffer of the reader.
static PENDING: Mutex<VecDeque<u8>> = Mutex::new(VecDeque::new());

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
        // SAFETY: The handle is a console. Without this mode, only the display is worse.
        unsafe { SetConsoleMode(output, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) };
    }
}

pub(super) fn restore_original() {
    if let Some(mode) = ORIGINAL_MODE.get() {
        // SAFETY: The handle was a console when the mode was read.
        unsafe { SetConsoleMode(handle(STD_INPUT_HANDLE), *mode) };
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
    if pending.is_empty() {
        let input = handle(STD_INPUT_HANDLE);
        if mode(input).is_none() {
            return io::stdin().read(chunk);
        }
        wait_for_key(input);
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
            return Err(io::ErrorKind::Interrupted.into());
        }
        let text = String::from_utf16_lossy(&units[..count as usize]);
        if line_mode & ENABLE_LINE_INPUT == 0 {
            pending.extend(text.as_bytes());
        } else {
            if line_mode & ENABLE_ECHO_INPUT == 0 {
                // Hidden input also hides the line break of the Enter key.
                let _ = io::stdout().write_all(b"\n");
                let _ = io::stdout().flush();
            }
            // Control+Z at the start of a line is the end of file of Windows.
            if text.starts_with('\u{1a}') {
                return Ok(0);
            }
            pending.extend(text.replace("\r\n", "\n").as_bytes());
        }
    }
    let count = chunk.len().min(pending.len());
    for (target, byte) in chunk.iter_mut().zip(pending.drain(..count)) {
        *target = byte;
    }
    Ok(count)
}

/// Waits for a key that gives a character, and removes the other events.
///
/// A console read keeps the mode that it had at its start. So the read starts
/// only when there is input, as on Unix. The console also reports the release
/// of a key and a change of the focus, which give no input.
fn wait_for_key(input: HANDLE) {
    loop {
        let mut record = INPUT_RECORD::default();
        let mut count = 0;
        // SAFETY: The handle is a console, and the pointers can receive one
        // record and its count. `KeyEvent` is the active field of a key event.
        unsafe {
            WaitForSingleObject(input, INFINITE);
            if PeekConsoleInputW(input, &mut record, 1, &mut count) == 0 {
                return;
            }
            if count == 0 {
                continue;
            }
            if u32::from(record.EventType) == KEY_EVENT
                && record.Event.KeyEvent.bKeyDown != 0
                && record.Event.KeyEvent.uChar.UnicodeChar != 0
            {
                return;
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
