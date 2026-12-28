//! A graphical runtime without a window, and the client of its Debug application.
use super::{Runtime, TempDirectory};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

pub struct Graphical {
    runtime: Runtime,
    endpoint: PathBuf,
    log: PathBuf,
}

/// Starts the runtime with the disk of `seed.img` in `directory`.
pub fn start(directory: &TempDirectory) -> Graphical {
    let log_path = directory.0.join("runtime.log");
    let log = fs::File::create(&log_path).unwrap();
    let runtime = Runtime(
        Command::new(env!("CARGO_BIN_EXE_native_example"))
            .args([
                "--display-driver",
                "headless",
                "--resolution",
                "480x320",
                "--no-network",
            ])
            .arg("--disk-size")
            .arg(super::DISK_SIZE.to_string())
            .arg("--disk-path")
            .arg(directory.0.join("drive.img"))
            .arg("--seed-image")
            .arg(directory.0.join("seed.img"))
            .env("TMPDIR", &directory.0)
            .env_remove("XILA_UI_CONTROL_ENDPOINT")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap(),
    );
    let user = fs::metadata(&directory.0).unwrap().uid();
    Graphical {
        runtime,
        endpoint: directory.0.join(format!("xila-debug-{user}/control.sock")),
        log: log_path,
    }
}

impl Graphical {
    pub fn is_running(&mut self) -> bool {
        self.runtime.0.try_wait().unwrap().is_none()
    }

    pub fn log(&self) -> String {
        fs::read_to_string(&self.log).unwrap()
    }

    /// One Debug request; `None` while the transport is not answering yet.
    pub fn request(&self, request: &Value) -> Option<Value> {
        let mut stream = UnixStream::connect(&self.endpoint).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        writeln!(stream, "{request}").ok()?;
        let mut response = String::new();
        BufReader::new(stream).read_line(&mut response).ok()?;
        serde_json::from_str(&response).ok()
    }

    /// The elements on the screen. The list is empty while the transport is not
    /// answering yet.
    pub fn elements(&self) -> Vec<Value> {
        self.request(&json!({"op": "ui_tree", "max_elements": 256, "max_depth": 24}))
            .and_then(|mut response| match response["result"]["elements"].take() {
                Value::Array(elements) => Some(elements),
                _ => None,
            })
            .unwrap_or_default()
    }
}
