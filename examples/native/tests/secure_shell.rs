//! OpenSSH signs in to the SSH server of the native runtime. Each test runs in
//! its own user and network namespaces, so that it needs no root rights and no
//! other computer can connect.
#![cfg(all(target_os = "linux", feature = "secure-shell-server"))]

use std::{
    env, fs,
    io::{Error, Read, Write},
    net::{SocketAddr, SocketAddrV4, TcpStream},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::fs::PermissionsExt,
    },
    path::Path,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use support::{
    Runtime, TempDirectory,
    console::{Console, PASSWORD, TIMEOUT, USER, log_in},
};

mod support;

drivers_std::instantiate_global_allocator!();

/// Set in the process inside the namespaces, to the identifier of the process outside.
const INSIDE: &str = "XILA_SECURE_SHELL_TEST";
const DEVICE: [u8; 4] = [192, 168, 69, 1];
/// The addresses of the computer. OpenSSH uses the first one.
const ADDRESSES: [&str; 5] = [
    "192.168.69.100",
    "192.168.69.101",
    "192.168.69.102",
    "192.168.69.103",
    "192.168.69.104",
];
/// The server refuses an address for one second after a failed connection.
const PAUSE: Duration = Duration::from_millis(1200);
/// The exit status of OpenSSH when it has no session.
const REFUSED: i32 = 255;
const PROMPT: &str = "tester@xila:/$ ";

/// Runs the test `name` again in new namespaces. Returns true in that process,
/// which has the network interface of the runtime.
fn enter_namespaces(name: &str) -> bool {
    if env::var_os(INSIDE).is_none() {
        let mut program = Command::new("unshare")
            .args(["--user", "--map-root-user", "--net", "--pid", "--fork"])
            .args(["--mount-proc", "--kill-child"])
            .arg(env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env(INSIDE, std::process::id().to_string())
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        // The pipe closes at the end of this process, also after a signal.
        let _input = program.stdin.take();
        let status = program.wait().unwrap();
        assert!(status.success(), "{status}");
        return false;
    }
    thread::spawn(|| {
        // The process outside ended. This one is the first process of its
        // namespace, so each program in it also ends.
        let _ = std::io::stdin().read(&mut [0]);
        std::process::exit(1);
    });
    ip("tuntap add dev xila0 mode tap");
    for address in ADDRESSES {
        ip(&format!("address add {address}/24 dev xila0"));
    }
    ip("link set xila0 up");
    true
}

fn ip(arguments: &str) {
    let status = Command::new("ip").args(arguments.split(' ')).status();
    assert!(status.unwrap().success(), "ip {arguments}");
}

/// A device with the account of the console, and a computer with its key.
struct Fixture {
    console: Console,
    // The runtime stops before its directory goes away.
    runtime: Runtime,
    directory: TempDirectory,
}

impl Fixture {
    fn new(name: &str) -> Self {
        // Process identifiers start again at one in the namespace.
        let name = format!("{name}-{}", env::var(INSIDE).unwrap());
        let (directory, runtime, console) = log_in(&name, &["--interface-name", "xila0"]);
        for key in ["key", "other"] {
            let status = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", "test", "-f"])
                .arg(directory.0.join(key))
                .status();
            assert!(status.unwrap().success());
        }
        let wrong: String = PASSWORD.chars().rev().chain(['x']).collect();
        for (name, password) in [("password", &*PASSWORD), ("wrong-password", &wrong)] {
            let program = directory.0.join(name);
            fs::write(&program, format!("#!/bin/sh\necho '{password}'\n")).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let key = fs::read_to_string(directory.0.join("key.pub")).unwrap();
        let mut fixture = Self {
            console,
            runtime,
            directory,
        };
        let home = format!("/users/{USER}/.ssh");
        for command in [
            format!("mkdir {home}"),
            format!("echo {} > {home}/authorized_keys", key.trim()),
            format!("chmod 700 {home}"),
            format!("chmod 600 {home}/authorized_keys"),
        ] {
            fixture.command(&command);
        }
        fixture
    }

    /// Runs a command on the console, and returns its output.
    fn command(&mut self, command: &str) -> String {
        self.console.type_line(command);
        self.console.wait_for("\n");
        self.console.wait_for("$ ")
    }

    /// Runs a command on the console as root.
    fn sudo(&mut self, command: &str) -> String {
        self.console.sudo(command);
        self.console.wait_for("$ ")
    }

    /// Runs `sudo secure_shell`, and returns its output.
    fn control(&mut self, arguments: &str) -> String {
        self.sudo(&format!("secure_shell {arguments}"))
    }

    fn enable(&mut self) {
        self.control("enable");
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let output = self.run(USER, "key", "pwd");
            if output.status.code() == Some(0) {
                return;
            }
            eprintln!("{output:?}");
            assert!(Instant::now() < deadline, "the server accepts no client");
            thread::sleep(PAUSE);
        }
    }

    /// OpenSSH with one key, or with the password, and without the files of the
    /// person that runs the test.
    fn client(&self, user: &str, credential: &str) -> Command {
        let path = |name: &str| self.directory.0.join(name).display().to_string();
        let mut command = Command::new("ssh");
        command.args(["-F", "/dev/null"]).env("LANG", "C.UTF-8");
        for option in [
            // The usual configuration of OpenSSH sends the language.
            "SendEnv=LANG",
            "IdentitiesOnly=yes",
            "IdentityAgent=none",
            "GlobalKnownHostsFile=/dev/null",
            "StrictHostKeyChecking=accept-new",
            "NumberOfPasswordPrompts=1",
            "ConnectTimeout=10",
            // A client of a device that stopped must end.
            "ServerAliveInterval=10",
            // A longer transfer changes the keys several times.
            "RekeyLimit=32K",
            &format!("UserKnownHostsFile={}", path("known")),
        ] {
            command.args(["-o", option]);
        }
        if credential.ends_with("password") {
            command
                .args(["-o", "PubkeyAuthentication=no"])
                .env("SSH_ASKPASS", path(credential))
                .env("SSH_ASKPASS_REQUIRE", "force");
        } else {
            command.args(["-o", "PasswordAuthentication=no", "-i", &path(credential)]);
        }
        command.arg(format!("{user}@192.168.69.1"));
        command
    }

    fn run(&self, user: &str, credential: &str, remote: &str) -> Output {
        run_with_input(self.client(user, credential).arg(remote), b"")
    }

    /// Checks that a client gets no session, and waits for the end of the pause.
    fn refused(&self, user: &str, credential: &str) -> String {
        let output = self.run(user, credential, "pwd");
        assert_eq!(output.status.code(), Some(REFUSED), "{output:?}");
        thread::sleep(PAUSE);
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    /// Waits until a client that is gone gave its place back.
    fn wait_for_a_place(&self) {
        // Less than the 90 seconds of a client without a network.
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.run(USER, "key", "pwd").status.code() != Some(0) {
            assert!(Instant::now() < deadline, "a lost client keeps its place");
            thread::sleep(PAUSE);
        }
    }

    /// Stops the device, and checks that it committed its storage.
    fn shut_down(&mut self) {
        let process = self.runtime.0.id() as libc::pid_t;
        // SAFETY: the process is a child that nothing waited for.
        assert_eq!(unsafe { libc::kill(process, libc::SIGTERM) }, 0);
        let status = end_before(&mut self.runtime, Duration::from_secs(20));
        assert_eq!(status, Some(128 + libc::SIGTERM));
    }

    fn session(&self) -> (Console, Runtime) {
        let (mut session, client) = Console::start(&mut self.client(USER, "key"));
        session.wait_for(PROMPT);
        (session, client)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if thread::panicking() {
            eprintln!("The device printed:\n{}", self.console.transcript());
        }
    }
}

/// Runs a client until its end, and sends `input` at the same time.
fn run_with_input(client: &mut Command, input: &[u8]) -> Output {
    let mut client = client
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = client.stdin.take().unwrap();
    thread::scope(|scope| {
        // The client can end before it reads its input.
        scope.spawn(move || drop(stdin.write_all(input)));
        client.wait_with_output().unwrap()
    })
}

/// Waits for the end of a client, and returns its exit status.
fn end(mut client: Runtime) -> Option<i32> {
    end_before(&mut client, Duration::from_secs(45))
}

fn end_before(program: &mut Runtime, limit: Duration) -> Option<i32> {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = program.0.try_wait().unwrap() {
            return status.code();
        }
        assert!(Instant::now() < deadline, "the program did not end");
        thread::sleep(Duration::from_millis(20));
    }
}

fn fingerprint(text: &str) -> &str {
    let start = text.find("SHA256:").unwrap();
    // The hash has 43 characters in this form.
    &text[start..start + "SHA256:".len() + 43]
}

fn known_fingerprint(directory: &Path) -> String {
    let output = Command::new("ssh-keygen")
        .args(["-l", "-f"])
        .arg(directory.join("known"))
        .output()
        .unwrap();
    fingerprint(&String::from_utf8_lossy(&output.stdout)).into()
}

#[test]
fn an_administrator_controls_who_signs_in() {
    if !enter_namespaces("an_administrator_controls_who_signs_in") {
        return;
    }
    let mut device = Fixture::new("secure-shell-settings");
    assert!(device.refused(USER, "key").contains("refused"));
    device.enable();

    // The client and the console show the same host key.
    let shown = device.control("fingerprint");
    assert_eq!(known_fingerprint(&device.directory.0), fingerprint(&shown));

    // Passwords are off at first, and the server does not offer them.
    assert!(device.refused(USER, "password").contains("(publickey)"));
    device.control("enable passwords");
    let message = device.refused(USER, "wrong-password");
    assert!(message.contains("(password,publickey)"), "{message}");
    let output = device.run(USER, "password", "pwd");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    device.control("disable passwords");
    device.refused(USER, "password");

    device.refused(USER, "other");
    // Root has the same key, in a file that the server accepts for a user.
    let (from, to) = (format!("/users/{USER}/.ssh"), "/users/root/.ssh");
    for command in [
        &format!("mkdir {to}"),
        &format!("cp {from}/authorized_keys {to}/authorized_keys"),
        &format!("chmod 700 {to}"),
        &format!("chmod 600 {to}/authorized_keys"),
        "chmod 700 /users/root",
    ] {
        device.sudo(&format!("command_line_shell -c \"{command}\""));
        let status = device.command("echo status=$?");
        assert!(status.contains("status=0"), "{command}: {status}");
    }
    device.refused("root", "key");
    device.refused("nobody", "key");

    // A session has the standard streams, the exit status and the rights of its user.
    let text: Vec<u8> = (0..300_000)
        .map(|index| b'a' + (index % 26) as u8)
        .collect();
    let output = run_with_input(device.client(USER, "key").args(["-v", "cat"]), &text);
    let messages = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{messages}");
    assert!(output.stdout == text, "the bytes changed");
    let key_changes = messages.matches("SSH2_MSG_NEWKEYS received").count();
    assert!(key_changes > 2, "{messages}");
    let output = device.run(USER, "key", "no-such-command");
    assert_eq!(output.status.code(), Some(127));
    let host_key = "/configuration/system/owner-secure_shell_host_key";
    let output = device.run(USER, "key", &format!("cat {host_key}"));
    assert!(!matches!(output.status.code(), Some(0 | REFUSED)));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("ed25519"));

    // `disable` keeps the open sessions, and `--now` ends them.
    let (mut session, client) = device.session();
    device.control("disable");
    assert!(device.refused(USER, "key").contains("refused"));
    session.type_line("echo still' 'open");
    session.wait_for("still open");
    device.control("disable --now");
    assert_ne!(end(client), Some(0));

    // A new host key is a changed key for the client.
    device.enable();
    device.control("renew-host-key");
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let refusal = device.refused(USER, "key");
        if refusal.contains("HAS CHANGED") {
            break;
        }
        eprintln!("{refusal}");
        assert!(Instant::now() < deadline, "the host key did not change");
    }
}

#[test]
fn sessions_edit_lines_and_stop_programs() {
    if !enter_namespaces("sessions_edit_lines_and_stop_programs") {
        return;
    }
    let mut device = Fixture::new("secure-shell-sessions");
    device.enable();

    // The quotes make the output different from the echo of the command.
    let (mut first, first_client) = device.session();
    first.type_line("ecX\x7fho edited' 'line");
    first.wait_for("edited line");
    first.wait_for(PROMPT);

    // The password of `sudo` has no echo.
    first.sudo("secure_shell status");
    assert!(!first.wait_for(PROMPT).contains(PASSWORD.as_str()));

    // Each command finds the place of the one before, which ends at that time.
    for _ in 0..10 {
        assert_eq!(device.run(USER, "key", "pwd").status.code(), Some(0));
    }

    let (mut second, second_client) = device.session();
    assert!(device.refused(USER, "key").contains("refused"));

    // Control+C stops a program that does not read, also when its input is full,
    // and the shell does not run that input. A lost client gives its place back,
    // and the other session continues.
    first.type_line("sleep 600");
    thread::sleep(Duration::from_secs(1));
    let commands = "echo not' 'run\r".repeat(100);
    first.output.write_all(commands.as_bytes()).unwrap();
    thread::sleep(Duration::from_secs(2));
    first.output.write_all(b"\x03").unwrap();
    first.wait_for(PROMPT);
    first.type_line("echo the' 'end");
    assert!(!first.wait_for("the end").contains("not run"));
    drop(second_client);
    device.wait_for_a_place();
    second.output.flush().unwrap();

    // The same for a client of a command that does not read its input.
    let mut third = device
        .client(USER, "key")
        .arg("sleep 600")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = third.stdin.take().unwrap();
    let third = Runtime(third);
    thread::sleep(Duration::from_secs(2));
    // The input of the connection stops only when a second packet waits.
    for _ in 0..9 {
        input.write_all(&[b'a'; 100]).unwrap();
        thread::sleep(Duration::from_millis(50));
    }
    thread::sleep(Duration::from_secs(1));
    drop(third);
    device.wait_for_a_place();
    let tasks = device.command("processes");
    assert_eq!(tasks.matches("Secure shell session").count(), 1, "{tasks}");
    first.type_line("exit");
    assert_eq!(end(first_client), Some(0));
}

#[test]
fn a_shutdown_stops_a_session_that_writes() {
    if !enter_namespaces("a_shutdown_stops_a_session_that_writes") {
        return;
    }
    let mut device = Fixture::new("secure-shell-shutdown");
    device.enable();
    // The program has a file open, which blocks the end of the storage.
    let mut client = device
        .client(USER, "key")
        .arg(format!("cat > /users/{USER}/file"))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = client.stdin.take().unwrap();
    let client = Runtime(client);
    input.write_all(&[b'a'; 700]).unwrap();
    let deadline = Instant::now() + TIMEOUT;
    while !device
        .command(&format!("ls /users/{USER}"))
        .contains("file")
    {
        assert!(Instant::now() < deadline, "the program did not start");
    }
    device.shut_down();
    assert_ne!(end(client), Some(0));
}

#[test]
fn a_shutdown_does_not_wait_for_a_lost_client() {
    if !enter_namespaces("a_shutdown_does_not_wait_for_a_lost_client") {
        return;
    }
    let mut device = Fixture::new("secure-shell-lost");
    device.enable();
    let (_session, _client) = device.session();
    // Nothing answers the device from now on.
    ip(&format!("address delete {}/24 dev xila0", ADDRESSES[0]));
    device.shut_down();
}

/// The address of the SSH server or of a client, for the C library.
fn socket_address(address: [u8; 4], port: u16) -> libc::sockaddr_in {
    // SAFETY: the structure has integers only, and zero is valid for each one.
    let mut value: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    value.sin_family = libc::AF_INET as libc::sa_family_t;
    value.sin_port = port.to_be();
    value.sin_addr.s_addr = u32::from_ne_bytes(address);
    value
}

/// Connects from the last of the addresses of the computer that ends in `host`.
fn connect_from(host: u8) -> std::io::Result<TcpStream> {
    let size = size_of::<libc::sockaddr_in>() as libc::socklen_t;
    // SAFETY: the call has no pointers, and nothing else owns its result.
    let socket = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if socket < 0 {
        return Err(Error::last_os_error());
    }
    // SAFETY: the descriptor is new and open.
    let socket = unsafe { OwnedFd::from_raw_fd(socket) };
    let (source, device) = (
        socket_address([192, 168, 69, host], 0),
        socket_address(DEVICE, 22),
    );
    // SAFETY: the addresses are valid for `size` bytes during the calls.
    let result = unsafe {
        match libc::bind(socket.as_raw_fd(), (&raw const source).cast(), size) {
            0 => libc::connect(socket.as_raw_fd(), (&raw const device).cast(), size),
            error => error,
        }
    };
    match result {
        0 => Ok(TcpStream::from(socket)),
        _ => Err(Error::last_os_error()),
    }
}

/// Starts a handshake from an address that no computer has, so that the answer
/// of the device gets no reply.
fn start_handshake(number: u8) {
    let source = [192, 168, 69, 150 + number];
    let mut segment = [0_u8; 20];
    segment[..2].copy_from_slice(&(20_000 + u16::from(number)).to_be_bytes());
    segment[2..4].copy_from_slice(&22_u16.to_be_bytes());
    // Twenty bytes of header, the flag SYN and the window.
    segment[12..16].copy_from_slice(&[0x50, 0x02, 0x04, 0x00]);
    let sum: u32 = [&source[..], &DEVICE, &[0, 6, 0, 20], &segment]
        .concat()
        .chunks(2)
        .map(|word| u32::from(u16::from_be_bytes([word[0], word[1]])))
        .sum();
    let checksum = !((sum >> 16) + (sum & 0xFFFF)) as u16;
    segment[16..18].copy_from_slice(&checksum.to_be_bytes());
    // The system fills the length, the identifier and the checksum of the header.
    let header = [0x45, 0, 0, 0, 0, 0, 0, 0, 64, 6, 0, 0];
    let packet = [&header[..], &source, &DEVICE, &segment].concat();
    let device = socket_address(DEVICE, 0);
    // SAFETY: the pointers are valid for the sizes that go with them, and the
    // descriptor is new.
    let sent = unsafe {
        let socket = libc::socket(libc::AF_INET, libc::SOCK_RAW, libc::IPPROTO_RAW);
        assert!(socket >= 0, "{}", Error::last_os_error());
        let socket = OwnedFd::from_raw_fd(socket);
        libc::sendto(
            socket.as_raw_fd(),
            packet.as_ptr().cast(),
            packet.len(),
            0,
            (&raw const device).cast(),
            size_of_val(&device) as libc::socklen_t,
        )
    };
    assert_eq!(sent, packet.len() as isize, "{}", Error::last_os_error());
}

#[test]
fn a_client_without_a_shell_loses_its_place() {
    if !enter_namespaces("a_client_without_a_shell_loses_its_place") {
        return;
    }
    let mut device = Fixture::new("secure-shell-request");
    device.enable();
    let start = Instant::now();
    let client = device.client(USER, "key").arg("-N").spawn().unwrap();
    assert_eq!(end(Runtime(client)), Some(REFUSED));
    // The key exchange takes less than ten seconds of this time.
    let time = start.elapsed();
    assert!((30..40).contains(&time.as_secs()), "ended after {time:?}");
}

#[test]
fn silent_clients_do_not_keep_the_owner_out() {
    if !enter_namespaces("silent_clients_do_not_keep_the_owner_out") {
        return;
    }
    let mut device = Fixture::new("secure-shell-limits");
    device.enable();

    // The server ends a client that sends more than 4096 bytes before its key
    // proposal.
    thread::sleep(PAUSE);
    let mut client = connect_from(101).unwrap();
    client.write_all(b"SSH-2.0-test\r\n").unwrap();
    // The message "ignore" with 1000 bytes: the length of the packet and of the
    // padding, the number of the message and the length of its text.
    let mut packet = [0; 1016];
    packet[..10].copy_from_slice(&[0, 0, 3, 0xF4, 6, 2, 0, 0, 3, 0xE8]);
    for _ in 0..5 {
        // The server can end the connection before the last packet.
        let _ = client.write_all(&packet);
    }
    device.console.wait_for("too much input before the sign-in");
    client.set_read_timeout(Some(TIMEOUT)).unwrap();
    let _ = client.read_to_end(&mut Vec::new());

    let signs_in = || {
        let output = device.run(USER, "key", "pwd");
        let success = output.status.code() == Some(0);
        if !success {
            eprintln!("{output:?}");
        }
        success
    };

    // The server closes a client that sends nothing after five seconds. The
    // server has just seen another unknown address, from `enable`.
    thread::sleep(PAUSE);
    let start = Instant::now();
    let mut silent = connect_from(101).unwrap();
    silent.set_read_timeout(Some(TIMEOUT)).unwrap();
    let _ = silent.read_to_end(&mut Vec::new());
    let time = start.elapsed();
    assert!((4..15).contains(&time.as_secs()), "closed after {time:?}");
    thread::sleep(PAUSE);

    // Silent clients that always come back occupy the places. The address of the
    // owner is known after one sign-in, so it takes a place and keeps it.
    assert!(signs_in());
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        for host in [101, 102, 103, 104] {
            let stop = &stop;
            scope.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if let Ok(mut client) = connect_from(host) {
                        let _ = client.set_read_timeout(Some(Duration::from_secs(10)));
                        let _ = client.read_to_end(&mut Vec::new());
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            });
        }
        thread::sleep(Duration::from_secs(1));
        let count = (0..10).filter(|_| signs_in()).count();
        stop.store(true, Ordering::Relaxed);
        // Two clients at the same time occupy both listening sockets, and the
        // next one gets a refusal. Without the rule, at most three succeed.
        assert!(count >= 6, "the owner signed in {count} times of 10");
    });
    thread::sleep(Duration::from_secs(7));

    // One incomplete handshake leaves a second listening socket. Two of them
    // refuse new clients until their limit of ten seconds.
    start_handshake(1);
    thread::sleep(Duration::from_millis(200));
    assert!(signs_in());
    start_handshake(2);
    start_handshake(3);
    let start = Instant::now();
    let device_address = SocketAddr::V4(SocketAddrV4::new(DEVICE.into(), 22));
    while TcpStream::connect_timeout(&device_address, Duration::from_secs(1)).is_err() {
        let time = start.elapsed();
        assert!(time.as_secs() < 40, "no client after {time:?}");
        thread::sleep(Duration::from_millis(100));
    }
}
