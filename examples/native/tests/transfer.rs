//! A host logs in on the console of the native runtime through a pseudo
//! terminal. One test starts the `transfer` responder and copies a file to it
//! with the console protocol. The other test checks who can open the console
//! input.
#![cfg(all(target_os = "linux", feature = "console_management"))]

use std::{
    io::Write,
    ops::{Deref, DerefMut},
    time::Instant,
};

use console_protocol::{
    EntryKind, Event, FailureCode, HashAlgorithm, LineDecoder, MAXIMUM_DATA, MAXIMUM_LINE, Message,
    NO_REQUEST, SessionState, VERSION, encode_frame,
};
use sha2::{Digest, Sha256};
use support::{Runtime, TempDirectory, console::TIMEOUT};

mod support;

drivers_std::instantiate_global_allocator!();

const PATH: &str = "/temporary/received.bin";
const DIRECTORY: &str = "/temporary/registry";

/// The host side of the console.
struct Console {
    console: support::console::Console,
    decoder: LineDecoder,
    /// Number of the last request.
    number: u8,
}

impl Deref for Console {
    type Target = support::console::Console;

    fn deref(&self) -> &Self::Target {
        &self.console
    }
}

impl DerefMut for Console {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.console
    }
}

impl Console {
    fn send(&mut self, message: Message<'_>) {
        self.number = self.number % u8::MAX + 1;
        let mut line = [0; MAXIMUM_LINE];
        let length = encode_frame(self.number, &message, &mut line).unwrap();
        self.output.write_all(&line[..length]).unwrap();
    }

    /// Give the next frame of the answer to the last request to `receive`.
    fn receive<Value>(&mut self, receive: impl FnOnce(Message<'_>) -> Value) -> Value {
        self.receive_numbered(self.number, receive)
    }

    /// Give the next frame to `receive`, and check its number. Console text is
    /// skipped.
    fn receive_numbered<Value>(
        &mut self,
        number: u8,
        receive: impl FnOnce(Message<'_>) -> Value,
    ) -> Value {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let byte = self.next_byte(deadline);
            if let Some(Event::Line {
                frame: Some(frame), ..
            }) = self.decoder.push(byte)
            {
                let frame = frame.unwrap();
                assert_eq!(frame.number, number);
                return receive(frame.message.unwrap());
            }
        }
    }

    fn expect(&mut self, expected: Message<'_>) {
        self.receive(|message| assert_eq!(message, expected));
    }

    /// Wait for the greeting, and return the maximum size of a data frame.
    fn expect_greeting(&mut self) -> usize {
        self.receive_numbered(NO_REQUEST, |message| match message {
            Message::Welcome {
                version: VERSION,
                state: SessionState::Privileged,
                maximum_data,
                services,
            } if services.file_transfer => usize::from(maximum_data),
            message => panic!("unexpected greeting: {message:?}"),
        })
    }

    /// Run a program, check the size of its output, and return its status.
    fn run(&mut self, path: &str, arguments: &str) -> i32 {
        self.send(Message::Run { path, arguments });
        self.expect(Message::Done);
        let mut received = 0;
        loop {
            let status = self.receive(|message| match message {
                Message::Data { data } => {
                    received += data.len() as u32;
                    None
                }
                Message::Exited {
                    status,
                    output_size,
                } => {
                    assert_eq!(output_size, received);
                    Some(status)
                }
                message => panic!("unexpected response: {message:?}"),
            });
            if let Some(status) = status {
                return status;
            }
        }
    }

    /// Run `mkdir` as `xila device push-directory` does, and return its status.
    fn create_directory(&mut self, path: &str) -> i32 {
        self.run("command_line_shell", &format!("-c\0mkdir {path}"))
    }
}

fn log_in(name: &str) -> (TempDirectory, Runtime, Console) {
    let (directory, runtime, console) = support::console::log_in(name, &["--no-network"]);
    let decoder = LineDecoder::new();
    let console = Console {
        console,
        decoder,
        number: NO_REQUEST,
    };
    (directory, runtime, console)
}

#[test]
fn the_console_input_belongs_to_root() {
    let (_directory, _runtime, mut console) = log_in("console-input");

    console.type_line("cat /devices/standard_io/input");
    console.wait_for("Permission denied");
    console.wait_for("$ ");

    // A second shell gets the open input of the session. The quotes make the
    // output different from the echo of the command.
    console.type_line("command_line_shell");
    console.wait_for("$ ");
    console.type_line("echo second' 'shell");
    console.wait_for("second shell");
    console.wait_for("$ ");
    console.type_line("exit");
    console.wait_for("$ ");
    console.type_line("echo first' 'shell");
    console.wait_for("first shell");
    console.wait_for("$ ");
}

#[test]
fn a_host_copies_a_file_over_the_console() {
    let (_directory, runtime, mut console) = log_in("transfer");

    // With `terminal-interrupt`, a Control+C that reaches Xila as a signal does
    // not power it off. The commands below then still get an answer.
    if cfg!(feature = "terminal-interrupt") {
        for _ in 0..2 {
            // SAFETY: the process is a child that `runtime` still owns.
            let result = unsafe { libc::kill(runtime.0.id() as libc::pid_t, libc::SIGINT) };
            assert_eq!(result, 0, "{}", std::io::Error::last_os_error());
        }
    }

    // The run-time gate is closed until root opens it.
    console.sudo("transfer serve");
    console.wait_for("Device transfer is disabled.");
    console.wait_for("$ ");
    console.sudo("transfer enable");
    console.wait_for("$ ");

    console.sudo("transfer serve");
    assert_eq!(console.expect_greeting(), MAXIMUM_DATA);

    // Bytes of every value, in more than one chunk.
    let content: Vec<u8> = (0..3000u32)
        .map(|index| (index.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let digest: [u8; 32] = Sha256::digest(&content).into();

    console.send(Message::WriteBegin {
        path: PATH,
        size: content.len() as u64,
        mode: None,
    });
    console.expect(Message::Done);
    // A board console with a 256-byte input queue takes 176 bytes for each
    // frame; the protocol permits any size up to the announced maximum.
    for chunk in content.chunks(176) {
        console.send(Message::WriteData { data: chunk });
        console.expect(Message::Done);
    }
    console.send(Message::WriteEnd {
        algorithm: HashAlgorithm::Sha256,
        digest,
    });
    console.expect(Message::Done);

    console.send(Message::Statistics { path: PATH });
    console.expect(Message::FileStatistics {
        kind: EntryKind::File,
        size: content.len() as u64,
    });

    console.send(Message::Read { path: PATH });
    let mut stored = Vec::new();
    loop {
        let end = console.receive(|message| match message {
            Message::Data { data } => {
                stored.extend_from_slice(data);
                false
            }
            Message::DataEnd {
                algorithm: HashAlgorithm::Sha256,
                digest: received,
            } => {
                assert_eq!(received, digest);
                true
            }
            message => panic!("unexpected response: {message:?}"),
        });
        if end {
            break;
        }
    }
    assert_eq!(stored, content);

    // A host runs the package installer through the same session.
    assert_eq!(console.run("package", "list"), 0);

    console.send(Message::End);
    console.expect(Message::Done);
    console.wait_for("$ ");

    // `xila device push-directory` starts the session without `sudo`. The
    // protocol has no request for a directory, so the shell creates it.
    console.type_line("transfer serve");
    console.expect_greeting();
    console.send(Message::Statistics { path: DIRECTORY });
    console.receive(|message| match message {
        Message::Failure {
            code: FailureCode::NotFound,
            ..
        } => {}
        message => panic!("unexpected response: {message:?}"),
    });
    let nested = format!("{DIRECTORY}/packages");
    assert_ne!(
        console.create_directory(&nested),
        0,
        "the parent is missing"
    );
    assert_eq!(console.create_directory(DIRECTORY), 0);
    assert_eq!(console.create_directory(&nested), 0);
    console.send(Message::Statistics { path: &nested });
    console.receive(|message| match message {
        Message::FileStatistics {
            kind: EntryKind::Directory,
            ..
        } => {}
        message => panic!("unexpected response: {message:?}"),
    });

    // The session writes in the new directory.
    let entry = b"entry";
    console.send(Message::WriteBegin {
        path: &format!("{nested}/1.0.0.json"),
        size: entry.len() as u64,
        mode: Some(0o644),
    });
    console.expect(Message::Done);
    console.send(Message::WriteData { data: entry });
    console.expect(Message::Done);
    console.send(Message::WriteEnd {
        algorithm: HashAlgorithm::Sha256,
        digest: Sha256::digest(entry).into(),
    });
    console.expect(Message::Done);

    console.send(Message::End);
    console.expect(Message::Done);
    console.wait_for("$ ");
}
