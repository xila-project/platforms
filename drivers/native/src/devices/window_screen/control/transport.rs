#[cfg(unix)]
use std::os::unix::{
    fs::{FileTypeExt, MetadataExt, PermissionsExt},
    net::{UnixListener, UnixStream},
};
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

use super::endpoint::endpoint_path;
use debug_protocol::{MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES};

const MAX_TRANSPORT_RESPONSE_BYTES: usize =
    MAX_RESPONSE_BYTES + debug_protocol::MAX_SCREENSHOT_BYTES;

pub(crate) struct PendingRequest {
    pub bytes: Vec<u8>,
    pub response: Sender<Vec<u8>>,
}

pub struct ControlServer {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    endpoint: PathBuf,
}

impl ControlServer {
    pub(crate) fn start(sender: SyncSender<PendingRequest>) -> Result<Self, String> {
        let endpoint = endpoint_path()?;
        let listener = bind_private_endpoint(&endpoint)?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("Failed to configure local endpoint: {error}"))?;

        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = thread::Builder::new()
            .name("xila-debug-control".into())
            .spawn(move || serve(listener, sender, thread_stop))
            .map_err(|error| format!("Failed to start debug transport: {error}"))?;

        Ok(Self {
            stop,
            thread: Some(thread),
            endpoint,
        })
    }

    pub fn endpoint(&self) -> &std::path::Path {
        &self.endpoint
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = fs::remove_file(&self.endpoint);
    }
}

/// Accepts only a socket of the current user, because the caller removes it.
#[cfg(unix)]
fn is_own_socket(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_socket() && metadata.uid() == unsafe { libc::geteuid() }
}

/// Windows stores a socket as a file with a reparse point.
#[cfg(windows)]
fn is_own_socket(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.is_file() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn bind_private_endpoint(endpoint: &std::path::Path) -> Result<UnixListener, String> {
    if let Ok(metadata) = fs::symlink_metadata(endpoint) {
        if !is_own_socket(&metadata) {
            return Err("Refusing to replace an unowned or non-socket endpoint.".into());
        }
        match UnixStream::connect(endpoint) {
            Ok(_) => return Err("A debug control endpoint is already active.".into()),
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
                fs::remove_file(endpoint)
                    .map_err(|error| format!("Failed to remove stale owned endpoint: {error}"))?;
            }
            Err(error) => return Err(format!("Cannot verify existing endpoint: {error}")),
        }
    }

    let listener = UnixListener::bind(endpoint)
        .map_err(|error| format!("Failed to bind debug endpoint: {error}"))?;
    #[cfg(unix)]
    fs::set_permissions(endpoint, fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("Failed to secure debug endpoint: {error}"))?;
    Ok(listener)
}

fn serve(listener: UnixListener, sender: SyncSender<PendingRequest>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((stream, _)) => serve_request(stream, &sender, &stop),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => {
                log::error!("Native debug endpoint failed: {error}");
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn serve_request(mut stream: UnixStream, sender: &SyncSender<PendingRequest>, stop: &AtomicBool) {
    if stream.set_nonblocking(true).is_err() {
        return;
    }
    let mut bytes = Vec::with_capacity(1024);
    let deadline = Instant::now() + Duration::from_secs(5);
    let read = loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        if Instant::now() >= deadline {
            break Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "Timed out waiting for a request.",
            ));
        }
        let mut chunk = [0; 1024];
        match stream.read(&mut chunk) {
            Ok(0) => break Ok(bytes.len()),
            Ok(length) => {
                bytes.extend_from_slice(&chunk[..length]);
                if bytes.len() > MAX_REQUEST_BYTES {
                    break Ok(bytes.len());
                }
                if bytes.contains(&b'\n') {
                    break Ok(bytes.len());
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => break Err(error),
        }
    };

    match read {
        Ok(length) if length <= MAX_REQUEST_BYTES => {
            let (response_sender, response_receiver): (Sender<Vec<u8>>, Receiver<Vec<u8>>) =
                std::sync::mpsc::channel();
            if sender
                .send(PendingRequest {
                    bytes,
                    response: response_sender,
                })
                .is_err()
            {
                write_response(
                    &mut stream,
                    b"{\"ok\":false,\"error\":{\"code\":\"debug_app_unavailable\",\"message\":\"Debug app is not running.\"}}\n",
                    stop,
                );
                return;
            }
            let response_deadline = std::time::Instant::now() + Duration::from_secs(30);
            let response = loop {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                let remaining =
                    response_deadline.saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    break Err(std::sync::mpsc::RecvTimeoutError::Timeout);
                }
                match response_receiver.recv_timeout(remaining.min(Duration::from_millis(50))) {
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    result => break result,
                }
            };
            match response {
                Ok(response) if response.len() <= MAX_TRANSPORT_RESPONSE_BYTES => {
                    write_response(&mut stream, &response, stop);
                }
                Ok(_) => {
                    write_response(
                        &mut stream,
                        b"{\"ok\":false,\"error\":{\"code\":\"response_too_large\",\"message\":\"Response exceeds the 64 KiB limit.\"}}\n",
                        stop,
                    );
                }
                Err(_) => {
                    write_response(
                        &mut stream,
                        b"{\"ok\":false,\"error\":{\"code\":\"debug_app_timeout\",\"message\":\"Debug app did not respond within 30 seconds.\"}}\n",
                        stop,
                    );
                }
            }
        }
        Ok(_) => {
            write_response(
                &mut stream,
                b"{\"ok\":false,\"error\":{\"code\":\"request_too_large\",\"message\":\"Request exceeds the 16 KiB limit.\"}}\n",
                stop,
            );
        }
        Err(error) => {
            let message = format!(
                "{{\"ok\":false,\"error\":{{\"code\":\"ipc_read_failed\",\"message\":{:?}}}}}\n",
                error.to_string()
            );
            write_response(&mut stream, message.as_bytes(), stop);
        }
    }
}

fn write_response(stream: &mut UnixStream, response: &[u8], stop: &AtomicBool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut offset = 0;
    while offset < response.len() {
        if stop.load(Ordering::Acquire) || Instant::now() >= deadline {
            return;
        }
        match stream.write(&response[offset..]) {
            Ok(0) => return,
            Ok(length) => offset += length,
            // macOS takes 8 KiB at a time, and a screenshot has 2 MB.
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_endpoint_replaces_only_a_socket_without_a_listener() {
        let directory = std::env::temp_dir().join(format!("xila-endpoint-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let endpoint = directory.join("socket");

        let listener = bind_private_endpoint(&endpoint).unwrap();
        assert!(bind_private_endpoint(&endpoint).is_err());
        // The socket stays when a process ends.
        drop(listener);
        drop(bind_private_endpoint(&endpoint).unwrap());

        fs::remove_file(&endpoint).unwrap();
        fs::write(&endpoint, "text").unwrap();
        assert!(bind_private_endpoint(&endpoint).is_err());
        assert_eq!(fs::read_to_string(&endpoint).unwrap(), "text");
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn endpoint_directory_is_private_and_stable() {
        let endpoint = endpoint_path().unwrap();
        let directory = endpoint.parent().unwrap();
        let metadata = fs::metadata(directory).unwrap();
        assert_eq!(metadata.mode() & 0o777, 0o700);
        assert!(
            directory
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("xila-debug-")
        );
    }
}
