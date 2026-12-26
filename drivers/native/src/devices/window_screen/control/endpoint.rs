//! The address of the debug transport.
//!
//! `xila-debug` includes this file directly. Then the client does not link the
//! graphics code of this library, whose symbols the linker of Windows requires.

use std::{fs, path::PathBuf};

#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};

pub fn endpoint_path() -> Result<PathBuf, String> {
    let directory = private_directory()?;

    let endpoint = std::env::var_os("XILA_UI_CONTROL_ENDPOINT")
        .map(PathBuf::from)
        .unwrap_or_else(|| directory.join("control.sock"));
    if endpoint.parent() != Some(directory.as_path()) {
        return Err(
            "XILA_UI_CONTROL_ENDPOINT must be inside the private runtime directory.".into(),
        );
    }
    Ok(endpoint)
}

/// The directory of the local application data is in the profile of the user, and
/// only the user, the administrators and the system can open it.
#[cfg(windows)]
fn private_directory() -> Result<PathBuf, String> {
    let profile = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set.")?;
    let directory = PathBuf::from(profile).join("xila-debug");
    fs::create_dir_all(&directory)
        .map_err(|error| format!("Failed to create debug runtime directory: {error}"))?;
    Ok(directory)
}

#[cfg(unix)]
fn private_directory() -> Result<PathBuf, String> {
    let uid = unsafe { libc::geteuid() };
    let directory = std::env::temp_dir().join(format!("xila-debug-{uid}"));
    match fs::create_dir(&directory) {
        Ok(()) => fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("Failed to secure runtime directory: {error}"))?,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(&directory)
                .map_err(|error| format!("Failed to inspect runtime directory: {error}"))?;
            if !metadata.is_dir() || metadata.uid() != uid || metadata.mode() & 0o077 != 0 {
                return Err("Debug runtime directory is not private to the current user.".into());
            }
        }
        Err(error) => return Err(format!("Failed to create debug runtime directory: {error}")),
    }
    Ok(directory)
}
