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
    fs::File,
    io::{BufRead, BufReader, IsTerminal, Write, stdin},
    mem::MaybeUninit,
    os::fd::{FromRawFd, OwnedFd},
    process::{Command, Stdio},
    ptr,
    task::{Context, Poll, Waker},
    thread,
    time::{Duration, Instant},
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
    #[cfg_attr(not(target_os = "macos"), expect(unused_mut))]
    let mut settings = unsafe { settings.assume_init() };
    // The macOS kernel sets this state flag when the canonical mode returns.
    #[cfg(target_os = "macos")]
    {
        settings.c_lflag &= !libc::PENDIN;
    }
    settings
}

/// Returns the master and slave descriptors of a new pseudo-terminal.
fn open_pseudo_terminal() -> (OwnedFd, OwnedFd) {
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
    // SAFETY: openpty returned two new descriptors.
    unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) }
}

fn poll_read(buffer: &mut [u8]) -> Poll<io_error::Result<usize>> {
    let mut context = Context::from_waker(Waker::noop());
    StandardInDevice.read(&mut context, buffer, 0)
}

/// Waits for the next read and returns its bytes.
fn read() -> Vec<u8> {
    let mut buffer = [0; 64];
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Poll::Ready(count) = poll_read(&mut buffer) {
            return buffer[..count.unwrap()].to_vec();
        }
        assert!(Instant::now() < deadline, "no input from the terminal");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn console_hidden_input_keys() {
    const CHILD: &str = "XILA_TEST_CONSOLE_HIDDEN_INPUT_KEYS";
    // The child asks the parent to type each of these, in order.
    const KEYS: [&str; 7] = [
        "\x04",
        "secret\x03",
        "ab\x04",
        "cd\n",
        "\x04",
        "text\n",
        "\x03\x04",
    ];

    if env::var_os(CHILD).is_some() {
        let mut keys = 0..;
        let mut type_next = || println!("type {}", keys.next().unwrap());
        let cooked = control(GET_TERMINAL_ATTRIBUTES, &()).unwrap();

        // The line editor leaves a host read that started in raw mode.
        control(SET_TERMINAL_ATTRIBUTES, &TerminalAttributes::RAW).unwrap();
        assert!(poll_read(&mut [0; 1]).is_pending());
        thread::sleep(Duration::from_millis(100));
        control(SET_TERMINAL_ATTRIBUTES, &cooked.with_echo(false)).unwrap();

        // End of input on an empty line reaches that read.
        type_next();
        assert_eq!(read(), b"");
        // Interrupt drops the line.
        type_next();
        assert_eq!(read(), b"");
        // End of input after some bytes sends them.
        type_next();
        assert_eq!(read(), b"ab");
        type_next();
        assert_eq!(read(), b"cd\n");
        type_next();
        assert_eq!(read(), b"");

        // Standard input does not end, and nothing of a cancelled line stays.
        control(SET_TERMINAL_ATTRIBUTES, &cooked).unwrap();
        type_next();
        assert_eq!(read(), b"text\n");

        // Raw input keeps the keys as bytes.
        control(SET_TERMINAL_ATTRIBUTES, &TerminalAttributes::RAW).unwrap();
        type_next();
        let mut bytes = read();
        while bytes.len() < 2 {
            bytes.extend(read());
        }
        assert_eq!(bytes, b"\x03\x04");
        control(SET_TERMINAL_ATTRIBUTES, &cooked).unwrap();
        return;
    }

    let (master, slave) = open_pseudo_terminal();
    let mut master = File::from(master);
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "console_hidden_input_keys", "--nocapture"])
        .env(CHILD, "")
        .stdin(slave)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        // The test harness writes the test name on the same line.
        if let Some((_, index)) = line.unwrap().rsplit_once("type ") {
            let keys = KEYS[index.parse::<usize>().unwrap()];
            master.write_all(keys.as_bytes()).unwrap();
        }
    }
    assert!(child.wait().unwrap().success());
}

#[test]
fn console_end_of_file_applies_to_one_read() {
    const CHILD: &str = "XILA_TEST_CONSOLE_END_OF_FILE";
    // The child asks the parent to type each of these, in order.
    const KEYS: [&str; 4] = ["\x04", "one\n", "\x04", "two\n"];

    if env::var_os(CHILD).is_some() {
        let mut keys = 0..;
        let mut type_next = || println!("type {}", keys.next().unwrap());
        let cooked = control(GET_TERMINAL_ATTRIBUTES, &()).unwrap();

        // The line editor leaves a pending host read that started in raw mode.
        control(SET_TERMINAL_ATTRIBUTES, &TerminalAttributes::RAW).unwrap();
        assert!(poll_read(&mut [0; 1]).is_pending());
        thread::sleep(Duration::from_millis(100));
        control(SET_TERMINAL_ATTRIBUTES, &cooked).unwrap();

        // The first end of file of a program reaches that read, and standard
        // input does not end.
        for expected in [b"".as_slice(), b"one\n", b"", b"two\n"] {
            type_next();
            assert_eq!(read(), expected);
        }
        return;
    }

    let (master, slave) = open_pseudo_terminal();
    let mut master = File::from(master);
    let mut child = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "console_end_of_file_applies_to_one_read",
            "--nocapture",
        ])
        .env(CHILD, "")
        .stdin(slave)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        // The test harness writes the test name on the same line.
        if let Some((_, index)) = line.unwrap().rsplit_once("type ") {
            let keys = KEYS[index.parse::<usize>().unwrap()];
            master.write_all(keys.as_bytes()).unwrap();
        }
    }
    assert!(child.wait().unwrap().success());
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
        let hidden_settings = host_terminal_settings();
        for index in [libc::VQUIT, libc::VINTR, libc::VEOF] {
            assert_eq!(hidden_settings.c_cc[index], libc::_POSIX_VDISABLE);
        }
        assert_eq!(
            hidden_settings.c_cc[libc::VEOL],
            host_settings.c_cc[libc::VINTR]
        );
        assert_eq!(
            hidden_settings.c_cc[libc::VEOL2],
            host_settings.c_cc[libc::VEOF]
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

    // Keep the master open while the child runs.
    let (_master, slave) = open_pseudo_terminal();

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

#[cfg(feature = "terminal-interrupt")]
#[task::test]
async fn foreground_interrupt_without_a_reader() {
    use file_system::character_device::SET_FOREGROUND_TASK;
    const CHILD: &str = "XILA_TEST_FOREGROUND_INTERRUPT";
    if env::var_os(CHILD).is_some() {
        let manager = task::get_instance();
        let caller = manager.get_current_task_identifier().await;
        drivers_std::console::INTERRUPT.initialize(manager);
        let select = |generation: u64| {
            core::future::poll_fn(move |context| {
                StandardInDevice.control(
                    context,
                    SET_FOREGROUND_TASK::IDENTIFIER,
                    AnyByLayout::from(&generation),
                    AnyByLayout::from_mutable(&mut ()),
                )
            })
        };
        let saved = host_terminal_settings();
        select(manager.authority(caller).unwrap().generation())
            .await
            .unwrap();
        // A pending end of input must not block the next interrupt.
        println!("send end of input and interrupt");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !manager.termination_requested(caller) {
            assert!(Instant::now() < deadline);
            task::yield_now().await;
        }
        assert!(manager.take_interrupt(caller).unwrap());
        control(SET_TERMINAL_ATTRIBUTES, &TerminalAttributes::RAW).unwrap();
        println!("send raw");
        assert_eq!(read(), b"\x03");
        assert!(!manager.termination_requested(caller));
        control(SET_TERMINAL_ATTRIBUTES, &TerminalAttributes::INTERACTIVE).unwrap();
        select(0).await.unwrap();
        let restored = host_terminal_settings();
        assert_eq!(restored.c_cc, saved.c_cc);
        assert_eq!(restored.c_lflag, saved.c_lflag);
        return;
    }
    let (master, slave) = open_pseudo_terminal();
    let mut master = File::from(master);
    let mut child = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "foreground_interrupt_without_a_reader",
            "--nocapture",
        ])
        .env(CHILD, "")
        .stdin(slave)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut sent = 0;
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        if line.contains("send end of input and interrupt") {
            master.write_all(b"\x04\x03").unwrap();
            sent += 1;
        } else if line.contains("send raw") {
            master.write_all(b"\x03").unwrap();
            sent += 1;
        }
    }
    assert!(child.wait().unwrap().success());
    assert_eq!(sent, 2);
}

#[cfg(feature = "terminal-interrupt")]
#[task::test]
async fn foreground_paste_survives_a_slow_reader() {
    use file_system::character_device::SET_FOREGROUND_TASK;
    const CHILD: &str = "XILA_TEST_FOREGROUND_PASTE";
    let line = [b"a".repeat(99), vec![b'\n']].concat();
    let paste = line.repeat(200);
    if env::var_os(CHILD).is_some() {
        let manager = task::get_instance();
        let caller = manager.get_current_task_identifier().await;
        drivers_std::console::INTERRUPT.initialize(manager);
        let generation = manager.authority(caller).unwrap().generation();
        control(
            SET_TERMINAL_ATTRIBUTES,
            &TerminalAttributes::INTERACTIVE.with_echo(false),
        )
        .unwrap();
        core::future::poll_fn(|context| {
            StandardInDevice.control(
                context,
                SET_FOREGROUND_TASK::IDENTIFIER,
                AnyByLayout::from(&generation),
                AnyByLayout::from_mutable(&mut ()),
            )
        })
        .await
        .unwrap();
        println!("send paste");
        let mut received = Vec::new();
        // A busy computer can sleep much longer than 2 ms before each of the 200 reads.
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut bytes = [0; 100];
        while received.len() < paste.len() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
            if let Poll::Ready(count) = poll_read(&mut bytes) {
                received.extend_from_slice(&bytes[..count.unwrap()]);
            }
        }
        restore_terminal();
        assert_eq!(received.len(), paste.len());
        assert_eq!(received, paste);
        return;
    }
    let (master, slave) = open_pseudo_terminal();
    let mut master = File::from(master);
    let mut child = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "foreground_paste_survives_a_slow_reader",
            "--nocapture",
        ])
        .env(CHILD, "")
        .stdin(slave)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        if line.unwrap().contains("send paste") {
            master.write_all(&paste).unwrap();
        }
    }
    assert!(child.wait().unwrap().success());
}
