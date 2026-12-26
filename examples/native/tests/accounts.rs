//! Account loading failures must not panic, open first-account creation, or allow login.
#![cfg(target_os = "linux")]

mod support;

use std::{
    fs,
    io::Write,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

drivers_std::instantiate_global_allocator!();

fn run_terminal_login(
    create_groups: bool,
    seed_marker_is_dir: bool,
    users_entries: &[(&str, &[u8])],
) -> (String, String) {
    let directory = support::TempDirectory::new("xila-native-accounts");
    let seed_path = directory.0.join("seed.img");
    let disk_path = directory.0.join("drive.img");
    let stdout_path = directory.0.join("stdout.log");
    let stderr_path = directory.0.join("stderr.log");
    support::create_seed_image(&seed_path, |file_system| {
        for path in ["/system", "/system/accounts", "/system/accounts/users"] {
            support::create_directory(file_system, path, 0o755);
        }
        if create_groups {
            support::create_directory(file_system, "/system/accounts/groups", 0o755);
        }
        if seed_marker_is_dir {
            support::create_directory(file_system, "/system/accounts/.seed-pending", 0o755);
        }
        for (name, contents) in users_entries {
            let entry_path = format!("/system/accounts/users/{name}");
            support::create_file(file_system, &entry_path, contents, 0o600);
        }
    });
    let stdout_file = fs::File::create(&stdout_path).unwrap();
    let stderr_file = fs::File::create(&stderr_path).unwrap();
    let mut runtime = support::Runtime(
        Command::new(env!("CARGO_BIN_EXE_native_example"))
            .args(["--terminal", "--no-network"])
            .arg("--disk-size")
            .arg(support::DISK_SIZE.to_string())
            .arg("--disk-path")
            .arg(&disk_path)
            .arg("--seed-image")
            .arg(&seed_path)
            .env("TMPDIR", &directory.0)
            .stdin(Stdio::piped())
            .stdout(stdout_file)
            .stderr(stderr_file)
            .spawn()
            .unwrap(),
    );
    if let Some(mut stdin) = runtime.0.stdin.take() {
        let _ = stdin.write_all(b"alice\nwrong-password\n");
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    while runtime.0.try_wait().unwrap().is_none() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(100));
    }
    let _ = runtime.0.kill();
    let _ = runtime.0.wait();
    let stdout = fs::read_to_string(&stdout_path).unwrap_or_default();
    let stderr = fs::read_to_string(&stderr_path).unwrap_or_default();
    (stdout, stderr)
}

fn assert_blocked_login(stdout: &str, stderr: &str) {
    assert!(
        !stdout.contains("panicked at") && !stderr.contains("panicked at"),
        "unexpected panic:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        !stdout.contains("No account exists. Create an account."),
        "must not offer first-account creation:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        !stdout.contains("New password:"),
        "must not prompt for a new password:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("User name: ") && stdout.contains("Password: "),
        "expected normal login prompt:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        !stdout.contains("alice@") && !stdout.contains("alice: /"),
        "must not start a session:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
}

#[test]
fn missing_groups_directory_is_recreated_and_blocks_first_account_and_login() {
    let (stdout, stderr) = run_terminal_login(false, false, &[("alice", b"{")]);
    assert_blocked_login(&stdout, &stderr);
}

#[test]
fn unreadable_seed_marker_logs_error_and_blocks_first_account_and_login() {
    let (stdout, stderr) = run_terminal_login(true, true, &[("alice", b"{")]);
    assert!(
        stderr.contains("Failed to initialize saved accounts"),
        "expected account load error on stderr, got:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("Failed to initialize saved accounts"),
        "expected account load error in log output, got:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_blocked_login(&stdout, &stderr);
}

#[test]
fn damaged_account_records_only_block_first_account_and_login() {
    let (stdout, stderr) = run_terminal_login(true, false, &[("damaged", b"{")]);
    assert_blocked_login(&stdout, &stderr);
}
