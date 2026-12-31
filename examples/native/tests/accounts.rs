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
    home: Option<&str>,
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
        if let Some(home) = home {
            support::create_directory(file_system, "/users", 0o755);
            support::create_directory(file_system, home, 0o700);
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
        let _ = stdin.write_all(b"alice\nsome-password\nsome-password\n");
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
    let (stdout, stderr) = run_terminal_login(false, None, &[("1000.json", b"{")]);
    assert_blocked_login(&stdout, &stderr);
}

#[test]
fn a_record_of_an_earlier_version_blocks_first_account_and_login() {
    let record = br#"{"version":1,"identifier":1000,"name":"alice","primary_group":1000,"home":"/users/alice","hash":"","salt":""}"#;
    let (stdout, stderr) = run_terminal_login(true, Some("/users/alice"), &[("alice", record)]);
    assert!(
        stdout.contains("Skipped an account record of an older version"),
        "expected an error in the log, got:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_blocked_login(&stdout, &stderr);
}

#[test]
fn the_home_of_an_earlier_account_blocks_the_first_account() {
    let (stdout, stderr) = run_terminal_login(true, Some("/users/alice"), &[]);
    assert!(
        stderr.contains("The storage holds files of an earlier account"),
        "expected a refusal, got:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        !stdout.contains("alice@"),
        "must not start a session:\n{stdout}"
    );
}

#[test]
fn damaged_account_records_only_block_first_account_and_login() {
    let (stdout, stderr) = run_terminal_login(true, None, &[("1000.json", b"{")]);
    assert_blocked_login(&stdout, &stderr);
}
