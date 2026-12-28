//! A runtime on a pseudo terminal, and the person at its console.
use super::{Runtime, TempDirectory, create_directory, create_file, create_seed_image};
use std::{
    fs,
    io::{Read, Write},
    os::fd::{FromRawFd, OwnedFd},
    process::{Command, Stdio},
    ptr,
    sync::{
        LazyLock,
        mpsc::{Receiver, RecvTimeoutError, channel},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const USER: &str = "tester";
/// The password of the account, different in each process.
pub static PASSWORD: LazyLock<String> = LazyLock::new(|| {
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    format!("{:032x}", time.as_nanos())
});
/// A debug build hashes passwords slowly, and continuous integration runners
/// are shared.
pub const TIMEOUT: Duration = Duration::from_secs(120);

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

/// The other side of the terminal of a program.
pub struct Console {
    pub output: fs::File,
    input: Receiver<u8>,
    /// Everything that the program printed, for failure messages.
    transcript: Vec<u8>,
    /// Bytes of the transcript that a wait already used.
    used: usize,
}

impl Console {
    /// Starts a program on a new pseudo terminal.
    pub fn start(command: &mut Command) -> (Self, Runtime) {
        let (output, terminal) = pseudo_terminal();
        let program = command
            .stdin(Stdio::from(terminal.try_clone().unwrap()))
            .stdout(Stdio::from(terminal.try_clone().unwrap()))
            .stderr(Stdio::from(terminal))
            .spawn()
            .unwrap();
        // The command keeps the terminal open, and the reader must see its end.
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut reader = output.try_clone().unwrap();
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
        let console = Self {
            output,
            input,
            transcript: Vec::new(),
            used: 0,
        };
        (console, Runtime(program))
    }

    pub fn next_byte(&mut self, deadline: Instant) -> u8 {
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

    /// Wait for `text`, and return what the program printed before it.
    pub fn wait_for(&mut self, text: &str) -> String {
        let deadline = Instant::now() + TIMEOUT;
        let start = self.used;
        loop {
            self.next_byte(deadline);
            if self.transcript[start..self.used].ends_with(text.as_bytes()) {
                return String::from_utf8_lossy(&self.transcript[start..self.used]).into_owned();
            }
        }
    }

    /// Everything that the program printed until now.
    pub fn transcript(&mut self) -> String {
        self.transcript.extend(self.input.try_iter());
        String::from_utf8_lossy(&self.transcript).into_owned()
    }

    pub fn type_line(&mut self, line: &str) {
        write!(self.output, "{line}\r").unwrap();
    }

    /// Run a command with `sudo`, which asks for the password.
    pub fn sudo(&mut self, command: &str) {
        self.type_line(&format!("sudo {command}"));
        self.wait_for(&format!("[sudo] Password for {USER}: "));
        self.type_line(&PASSWORD);
    }
}

/// Starts the runtime on a new disk in the directory `name`, and creates and
/// logs in the first account, which is a member of the `sudo` group.
pub fn log_in(name: &str, arguments: &[&str]) -> (TempDirectory, Runtime, Console) {
    let directory = TempDirectory::new(&format!("xila-native-{name}"));
    let seed = directory.0.join("seed.img");
    // A seed disk without accounts. The marker file makes the first start create
    // the `sudo` group, as for the seed of a board image.
    create_seed_image(&seed, |file_system| {
        create_directory(file_system, "/system", 0o755);
        create_directory(file_system, "/system/accounts", 0o700);
        create_file(
            file_system,
            xila::authentication::seed::SEED_PENDING_PATH,
            xila::authentication::seed::SEED_PENDING_CONTENT,
            0o644,
        );
    });
    let (mut console, runtime) = Console::start(
        Command::new(env!("CARGO_BIN_EXE_native_example"))
            .args(["--terminal", "--disk-size"])
            .arg(super::DISK_SIZE.to_string())
            .arg("--disk-path")
            .arg(directory.0.join("drive.img"))
            .arg("--seed-image")
            .arg(&seed)
            .args(arguments)
            .env("TMPDIR", &directory.0),
    );
    console.wait_for("User name: ");
    console.type_line(USER);
    console.wait_for("New password: ");
    console.type_line(&PASSWORD);
    console.wait_for("Confirm the new password: ");
    console.type_line(&PASSWORD);
    console.wait_for("$ ");
    (directory, runtime, console)
}
