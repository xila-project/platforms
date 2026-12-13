use crate::io::map_error;
use file_system::{
    ControlCommand, ControlCommandIdentifier,
    character_device::{GET_TERMINAL_ATTRIBUTES, SET_TERMINAL_ATTRIBUTES, TerminalAttributes},
};
use io_error::{Kind, Result};
use shared::AnyByLayout;
use std::{
    io,
    mem::MaybeUninit,
    os::fd::{AsRawFd, BorrowedFd, RawFd},
    sync::{Mutex, OnceLock},
};

// Keep the full host settings while the shell edits a command or reads a password.
static SAVED_SETTINGS: Mutex<Option<libc::termios>> = Mutex::new(None);

// Keep the host settings from before the first change, for exit paths that
// cannot lock SAVED_SETTINGS: signal handlers and panic hooks.
static ORIGINAL_SETTINGS: OnceLock<(RawFd, libc::termios)> = OnceLock::new();

/// Restores the host settings from before the first change, if any.
///
/// This function is async-signal-safe: it reads an initialized `OnceLock`
/// without locks or allocation and calls only `tcsetattr`.
pub(super) fn restore_original() {
    if let Some((descriptor, settings)) = ORIGINAL_SETTINGS.get() {
        // SAFETY: settings is an initialized termios value. A closed
        // descriptor only makes tcsetattr fail, and the result is ignored.
        unsafe { libc::tcsetattr(*descriptor, libc::TCSANOW, settings) };
    }
}

pub(super) fn control(
    descriptor: BorrowedFd<'_>,
    command: ControlCommandIdentifier,
    input: &AnyByLayout,
    output: &mut AnyByLayout,
) -> Result<()> {
    match command {
        GET_TERMINAL_ATTRIBUTES::IDENTIFIER => {
            *GET_TERMINAL_ATTRIBUTES::cast_output(output)? =
                attributes(&read_settings(descriptor)?);
            Ok(())
        }
        SET_TERMINAL_ATTRIBUTES::IDENTIFIER => {
            let requested = *SET_TERMINAL_ATTRIBUTES::cast_input(input)?;
            if !requested.has_only_known_flags() {
                return Err(Kind::InvalidArgument);
            }
            set_attributes(descriptor, requested)
        }
        _ => Err(Kind::Unsupported),
    }
}

fn attributes(settings: &libc::termios) -> TerminalAttributes {
    TerminalAttributes::RAW
        .with_echo(settings.c_lflag & libc::ECHO != 0)
        .with_canonical(settings.c_lflag & libc::ICANON != 0)
}

fn set_attributes(descriptor: BorrowedFd<'_>, requested: TerminalAttributes) -> Result<()> {
    let mut saved = SAVED_SETTINGS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let current = read_settings(descriptor)?;
    if attributes(&current) == requested {
        return Ok(());
    }

    let original = saved.unwrap_or(current);
    let original_attributes = attributes(&original);
    let mut updated = original;
    if requested != original_attributes {
        if original_attributes.is_canonical() && !requested.is_canonical() {
            // SAFETY: updated is an initialized termios value.
            unsafe { libc::cfmakeraw(&mut updated) };
            // Keep host output processing and the connection settings.
            updated.c_oflag = original.c_oflag;
            updated.c_cflag = original.c_cflag;
            updated.c_cc[libc::VMIN] = 1;
            updated.c_cc[libc::VTIME] = 0;
        }
        if requested.is_canonical() {
            updated.c_lflag |= libc::ICANON;
        }
        if requested.is_echo_enabled() {
            updated.c_lflag |= libc::ECHO;
        } else {
            updated.c_lflag &= !libc::ECHO;
            if requested.is_canonical() {
                updated.c_lflag |= libc::ECHONL;
            }
            // The native example does not handle SIGQUIT, so its default
            // action would end the process with echo off.
            updated.c_cc[libc::VQUIT] = libc::_POSIX_VDISABLE;
        }
    }

    ORIGINAL_SETTINGS.get_or_init(|| (descriptor.as_raw_fd(), original));
    // SAFETY: The descriptor is borrowed and updated is initialized.
    if unsafe { libc::tcsetattr(descriptor.as_raw_fd(), libc::TCSANOW, &updated) } != 0 {
        return Err(terminal_error());
    }
    *saved = (requested != original_attributes).then_some(original);
    Ok(())
}

fn read_settings(descriptor: BorrowedFd<'_>) -> Result<libc::termios> {
    let mut settings = MaybeUninit::uninit();
    // SAFETY: The descriptor is borrowed and the pointer can receive termios.
    if unsafe { libc::tcgetattr(descriptor.as_raw_fd(), settings.as_mut_ptr()) } != 0 {
        return Err(terminal_error());
    }
    // SAFETY: A successful tcgetattr initialized settings.
    Ok(unsafe { settings.assume_init() })
}

fn terminal_error() -> Kind {
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENOTTY) => Kind::Unsupported,
        _ => map_error(error),
    }
}
