//! A host logs in on the console of the native runtime through a pseudo
//! terminal. One test starts the `transfer` responder and copies a file to it
//! with the console protocol. The other test checks who can open the console
//! input.
#![cfg(all(target_os = "linux", feature = "development_transfer"))]

use std::{
    fs,
    io::{Read, Write},
    os::fd::{FromRawFd, OwnedFd},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr,
    sync::mpsc::{Receiver, RecvTimeoutError, channel},
    thread,
    time::{Duration, Instant},
};

use console_protocol::{
    EntryKind, Event, FailureCode, HashAlgorithm, LineDecoder, MAXIMUM_DATA, MAXIMUM_LINE, Message,
    VERSION, encode_frame,
};
use sha2::{Digest, Sha256};
use xila::file_system::{
    AccessFlags, AttributeFlags, Attributes, BaseOperations, Context, DirectBaseOperations,
    FileSystemOperations, Kind, Permissions,
    mbr::{Mbr, PartitionKind, XILA_DISK_SIGNATURE},
};

drivers_std::instantiate_global_allocator!();

const DISK_SIZE: u64 = 4 * 1024 * 1024;
const USER: &str = "tester";
const PASSWORD: &str = "transfer-test-password";
/// A debug build hashes passwords slowly, and continuous integration runners
/// are shared.
const TIMEOUT: Duration = Duration::from_secs(120);
const PATH: &str = "/temporary/received.bin";
const DIRECTORY: &str = "/temporary/registry";

struct Directory(PathBuf);

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Runtime(Child);

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A seed disk without accounts. The marker file makes the first start create
/// the `sudo` group, as for the seed of a board image. The first login then
/// creates the account.
fn seed(path: &Path) {
    fs::File::create_new(path)
        .unwrap()
        .set_len(DISK_SIZE)
        .unwrap();
    let drive = Box::leak(Box::new(
        drivers_std::drive_file::FileDrive::open(path).unwrap(),
    ));
    let partition = Mbr::format_disk_with_signature_and_partition(
        drive,
        XILA_DISK_SIGNATURE,
        PartitionKind::Xila,
    )
    .unwrap();
    let file_system = xila::little_fs::FileSystem::new_format(
        Box::leak(Box::new(partition)),
        xila::little_fs::Options::new(256),
    )
    .unwrap();
    let attributes = |kind, permissions| {
        Attributes::new()
            .set_mask(
                AttributeFlags::all().difference(AttributeFlags::Size | AttributeFlags::Links),
            )
            .set_kind(kind)
            .set_permissions(Permissions::from_octal(permissions).unwrap())
    };
    for (directory, permissions) in [("/system", 0o755), ("/system/accounts", 0o700)] {
        file_system
            .create_directory(directory.as_ref(), &Attributes::new())
            .unwrap();
        file_system
            .set_attributes(
                directory.as_ref(),
                &attributes(Kind::Directory, permissions),
            )
            .unwrap();
    }
    let marker = xila::authentication::seed::SEED_PENDING_PATH;
    file_system
        .create_file(marker.as_ref(), &Attributes::new())
        .unwrap();
    let mut context = Context::new_empty();
    file_system
        .lookup_file(&mut context, marker.as_ref(), AccessFlags::Write.into())
        .unwrap();
    file_system
        .write_sync(
            &mut context,
            xila::authentication::seed::SEED_PENDING_CONTENT,
            0,
        )
        .unwrap();
    file_system.close(&mut context).unwrap();
    file_system
        .set_attributes(marker.as_ref(), &attributes(Kind::File, 0o644))
        .unwrap();
    drop(file_system);
    DirectBaseOperations::flush_sync(drive).unwrap();
}

/// The two ends of a new pseudo terminal.
fn pseudo_terminal() -> (fs::File, OwnedFd) {
    let (mut controller, mut terminal) = (0, 0);
    // SAFETY: both pointers are valid, and the optional arguments are null.
    let result = unsafe {
        libc::openpty(
            &mut controller,
            &mut terminal,
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
        )
    };
    assert_eq!(result, 0, "{}", std::io::Error::last_os_error());
    for descriptor in [controller, terminal] {
        // SAFETY: the descriptor is open.
        unsafe { libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    // SAFETY: `openpty` returned two new descriptors that nothing else owns.
    unsafe {
        (
            fs::File::from_raw_fd(controller),
            OwnedFd::from_raw_fd(terminal),
        )
    }
}

/// The host side of the console.
struct Console {
    output: fs::File,
    input: Receiver<u8>,
    /// Everything that the runtime printed, for failure messages.
    transcript: Vec<u8>,
    /// Bytes of the transcript that a wait already used.
    used: usize,
    decoder: LineDecoder,
}

impl Console {
    fn new(controller: fs::File) -> Self {
        let mut reader = controller.try_clone().unwrap();
        let (sender, input) = channel();
        thread::spawn(move || {
            let mut bytes = [0; 256];
            while let Ok(count @ 1..) = reader.read(&mut bytes) {
                for &byte in &bytes[..count] {
                    if sender.send(byte).is_err() {
                        return;
                    }
                }
            }
        });
        Self {
            output: controller,
            input,
            transcript: Vec::new(),
            used: 0,
            decoder: LineDecoder::new(),
        }
    }

    fn next_byte(&mut self, deadline: Instant) -> u8 {
        if self.used == self.transcript.len() {
            match self
                .input
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(byte) => self.transcript.push(byte),
                Err(error @ (RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected)) => {
                    panic!("{error}: {}", String::from_utf8_lossy(&self.transcript))
                }
            }
        }
        let byte = self.transcript[self.used];
        self.used += 1;
        byte
    }

    /// Wait for `text`, and return what the runtime printed before it.
    fn wait_for(&mut self, text: &str) -> String {
        let deadline = Instant::now() + TIMEOUT;
        let start = self.used;
        loop {
            self.next_byte(deadline);
            if self.transcript[start..self.used].ends_with(text.as_bytes()) {
                return String::from_utf8_lossy(&self.transcript[start..self.used]).into_owned();
            }
        }
    }

    fn type_line(&mut self, line: &str) {
        write!(self.output, "{line}\r").unwrap();
    }

    /// Run a command with `sudo`, which asks for the password.
    fn sudo(&mut self, command: &str) {
        self.type_line(&format!("sudo {command}"));
        self.wait_for(&format!("[sudo] Password for {USER}: "));
        self.type_line(PASSWORD);
    }

    fn send(&mut self, message: Message<'_>) {
        let mut line = [0; MAXIMUM_LINE];
        let length = encode_frame(&message, &mut line).unwrap();
        self.output.write_all(&line[..length]).unwrap();
    }

    /// Give the next response frame to `receive`. Console text is skipped.
    fn receive<Value>(&mut self, receive: impl FnOnce(Message<'_>) -> Value) -> Value {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let byte = self.next_byte(deadline);
            if let Some(Event::Line {
                frame: Some(frame), ..
            }) = self.decoder.push(byte)
            {
                return receive(frame.unwrap());
            }
        }
    }

    fn expect(&mut self, expected: Message<'_>) {
        self.receive(|message| assert_eq!(message, expected));
    }

    /// Wait for the greeting, and return the maximum size of a data frame.
    fn expect_greeting(&mut self) -> usize {
        self.receive(|message| match message {
            Message::Welcome {
                version: VERSION,
                privileged: true,
                maximum_data,
                services,
            } if services.file_transfer => usize::from(maximum_data),
            message => panic!("unexpected greeting: {message:?}"),
        })
    }

    /// Run `mkdir` as `xila device push-directory` does, and return its status.
    fn create_directory(&mut self, path: &str) -> i32 {
        self.send(Message::Run {
            path: "command_line_shell",
            arguments: &format!("-c\0mkdir {path}"),
        });
        self.expect(Message::Done);
        self.receive(|message| match message {
            Message::Exited { status } => status,
            message => panic!("unexpected response: {message:?}"),
        })
    }
}

/// Starts the runtime on a new disk in the directory `name`, and creates and
/// logs in the first account, which is a member of the `sudo` group.
fn log_in(name: &str) -> (Directory, Runtime, Console) {
    let directory = Directory(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("xila-native-{name}-{}", std::process::id())),
    );
    fs::create_dir(&directory.0).unwrap();
    let seed_path = directory.0.join("seed.img");
    seed(&seed_path);

    let (controller, terminal) = pseudo_terminal();
    let runtime = Runtime(
        Command::new(env!("CARGO_BIN_EXE_native_example"))
            .args(["--terminal", "--no-network", "--disk-size"])
            .arg(DISK_SIZE.to_string())
            .arg("--disk-path")
            .arg(directory.0.join("drive.img"))
            .arg("--seed-image")
            .arg(&seed_path)
            .env("TMPDIR", &directory.0)
            .stdin(Stdio::from(terminal.try_clone().unwrap()))
            .stdout(Stdio::from(terminal.try_clone().unwrap()))
            .stderr(Stdio::from(terminal))
            .spawn()
            .unwrap(),
    );
    let mut console = Console::new(controller);

    console.wait_for("User name: ");
    console.type_line(USER);
    console.wait_for("New password: ");
    console.type_line(PASSWORD);
    console.wait_for("Confirm the new password: ");
    console.type_line(PASSWORD);
    console.wait_for("$ ");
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
    console.send(Message::Run {
        path: "package",
        arguments: "list",
    });
    console.expect(Message::Done);
    console.expect(Message::Exited { status: 0 });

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
