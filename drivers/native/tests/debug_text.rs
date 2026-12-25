use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::Command,
    thread,
};

#[cfg(unix)]
use std::os::unix::net::UnixListener;
#[cfg(windows)]
use uds_windows::UnixListener;

/// A socket path that stays below the `SUN_LEN` limit. It is relative to the
/// package directory, which is the working directory of the test and of the
/// client, so neither `TMPDIR` nor the checkout directory makes it longer.
struct SocketPath(PathBuf);

impl SocketPath {
    fn new(name: &str) -> Self {
        Self(format!(".xila-debug-{name}-{}.sock", std::process::id()).into())
    }
}

impl AsRef<Path> for SocketPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for SocketPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn text_retries_queue_full_and_unicode_prefixes() {
    let socket = SocketPath::new("text");
    let listener = UnixListener::bind(&socket).unwrap();
    let server = thread::spawn(move || {
        for (expected, response) in [
            (
                "é中",
                r#"{"ok":false,"error":{"code":"queue_full","message":"full"}}"#,
            ),
            (
                "é中",
                r#"{"ok":true,"result":{"queued_bytes":2,"complete":false}}"#,
            ),
            (
                "中",
                r#"{"ok":true,"result":{"queued_bytes":3,"complete":true}}"#,
            ),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut request)
                .unwrap();
            let request: serde_json::Value = serde_json::from_str(&request).unwrap();
            assert_eq!(request["text"], expected);
            writeln!(stream, "{response}").unwrap();
        }
    });
    let output = Command::new(env!("CARGO_BIN_EXE_xila-debug"))
        .arg("--endpoint")
        .arg(socket.as_ref())
        .args(["text", "é中"])
        .output()
        .unwrap();
    server.join().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["result"]["queued_bytes"], 5);
    assert_eq!(result["result"]["queued_events"], 4);
    assert_eq!(result["result"]["status"], "queued");
    assert_eq!(result["result"]["unicode_window_events"], "unsupported");
}

#[test]
fn disconnected_response_reports_uncertain_last_request() {
    let socket = SocketPath::new("disconnect");
    let listener = UnixListener::bind(&socket).unwrap();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut request = String::new();
        BufReader::new(stream).read_line(&mut request).unwrap();
    });
    let output = Command::new(env!("CARGO_BIN_EXE_xila-debug"))
        .arg("--endpoint")
        .arg(socket.as_ref())
        .args(["text", "abc"])
        .output()
        .unwrap();
    server.join().unwrap();
    assert!(!output.status.success());
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["error"]["confirmed_queued_bytes"], 0);
    assert_eq!(result["error"]["last_request_status"], "unknown");
}
