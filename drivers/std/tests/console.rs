#![cfg(any(target_os = "linux", target_os = "macos"))]

use drivers_std::console::{StandardInDevice, restore_terminal};
use file_system::{
    ControlCommand, DirectBaseOperations,
    character_device::{
        GET_TERMINAL_ATTRIBUTES, IS_A_TERMINAL, SET_TERMINAL_ATTRIBUTES, TerminalAttributes,
        TerminalFlags,
    },
};
use shared::AnyByLayout;
use std::{
    env,
    io::{IsTerminal, stdin},
    mem::MaybeUninit,
    os::fd::{FromRawFd, OwnedFd},
    process::{Command, Stdio},
    ptr,
    task::{Context, Poll, Waker},
};

fn control<C: ControlCommand>(_: C, input: &C::Input) -> io_error::Result<C::Output>
where
    C::Output: Default,
{
    let mut output = C::Output::default();
    let mut context = Context::from_waker(Waker::noop());
    match StandardInDevice.control(
        &mut context,
        C::IDENTIFIER,
        AnyByLayout::from(input),
        AnyByLayout::from_mutable(&mut output),
    ) {
        Poll::Ready(result) => result.map(|()| output),
        Poll::Pending => panic!("terminal control returned Pending"),
    }
}

fn host_terminal_settings() -> libc::termios {
    let mut settings = MaybeUninit::uninit();
    // SAFETY: Standard input is a pseudo-terminal. The pointer can receive termios.
    assert_eq!(
        unsafe { libc::tcgetattr(libc::STDIN_FILENO, settings.as_mut_ptr()) },
        0
    );
    // SAFETY: A successful tcgetattr initialized settings.
    unsafe { settings.assume_init() }
}

#[test]
fn console_password_prompt() {
    const CHILD: &str = "XILA_TEST_CONSOLE_PASSWORD_PROMPT";
    if let Some(expected) = env::var_os(CHILD) {
        assert_eq!(stdin().is_terminal(), expected == "terminal");
        if expected == "pipe" {
            assert_eq!(control(IS_A_TERMINAL, &()), Ok(0));
            assert_eq!(
                control(GET_TERMINAL_ATTRIBUTES, &()),
                Err(io_error::Kind::Unsupported)
            );
            assert_eq!(
                control(SET_TERMINAL_ATTRIBUTES, &TerminalAttributes::INTERACTIVE),
                Err(io_error::Kind::Unsupported)
            );
            return;
        }

        assert_eq!(control(IS_A_TERMINAL, &()), Ok(1));
        let host_settings = host_terminal_settings();
        let saved = control(GET_TERMINAL_ATTRIBUTES, &()).unwrap();
        assert_eq!(saved, TerminalAttributes::INTERACTIVE);

        let unknown = TerminalAttributes::new(TerminalFlags::from_bits_retain(1 << 31));
        assert_eq!(
            control(SET_TERMINAL_ATTRIBUTES, &unknown),
            Err(io_error::Kind::InvalidArgument)
        );

        control(SET_TERMINAL_ATTRIBUTES, &TerminalAttributes::RAW).unwrap();
        assert_eq!(
            control(GET_TERMINAL_ATTRIBUTES, &()),
            Ok(TerminalAttributes::RAW)
        );
        let raw_settings = host_terminal_settings();
        assert_eq!(
            raw_settings.c_lflag & (libc::ECHO | libc::ICANON | libc::ISIG),
            0
        );
        assert_eq!(raw_settings.c_iflag & libc::ICRNL, 0);
        assert_eq!(raw_settings.c_oflag, host_settings.c_oflag);
        control(SET_TERMINAL_ATTRIBUTES, &saved).unwrap();

        let hidden = saved.with_echo(false);
        control(SET_TERMINAL_ATTRIBUTES, &hidden).unwrap();
        assert_eq!(control(GET_TERMINAL_ATTRIBUTES, &()), Ok(hidden));
        assert_eq!(
            host_terminal_settings().c_lflag & (libc::ECHO | libc::ICANON | libc::ECHONL),
            libc::ICANON | libc::ECHONL
        );
        assert_eq!(
            host_terminal_settings().c_cc[libc::VQUIT],
            libc::_POSIX_VDISABLE
        );

        control(SET_TERMINAL_ATTRIBUTES, &saved).unwrap();
        assert_eq!(control(GET_TERMINAL_ATTRIBUTES, &()), Ok(saved));
        let restored = host_terminal_settings();
        assert_eq!(restored.c_lflag, host_settings.c_lflag);
        assert_eq!(restored.c_iflag, host_settings.c_iflag);
        assert_eq!(restored.c_cc, host_settings.c_cc);

        // Exit paths restore the host settings without the saved mode.
        control(SET_TERMINAL_ATTRIBUTES, &TerminalAttributes::RAW).unwrap();
        restore_terminal();
        let restored = host_terminal_settings();
        assert_eq!(restored.c_lflag, host_settings.c_lflag);
        assert_eq!(restored.c_iflag, host_settings.c_iflag);
        assert_eq!(restored.c_cc, host_settings.c_cc);
        return;
    }

    let mut master = -1;
    let mut slave = -1;
    // SAFETY: The pointers can receive descriptors. The optional buffers are null.
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        },
        0,
        "{}",
        std::io::Error::last_os_error()
    );
    // SAFETY: openpty returned two new descriptors. Keep the master open while the child runs.
    let (_master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };

    for (expected, input) in [("terminal", Stdio::from(slave)), ("pipe", Stdio::piped())] {
        let status = Command::new(env::current_exe().unwrap())
            .args(["--exact", "console_password_prompt", "--nocapture"])
            .env(CHILD, expected)
            .stdin(input)
            .status()
            .unwrap();
        assert!(status.success());
    }
}
