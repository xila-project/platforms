use std::path::Path;

use drivers_std::drive_file::FileDrive;
use xila::{
    executable::{self, ExecutableContext, Standard},
    file_system::{CharacterDevice, Permissions},
    io_error, little_fs, task, time, users,
    virtual_file_system::{self, ItemStatic, VirtualFileSystem},
};

pub(super) fn initialize_users_and_time()
-> time::Result<(&'static users::Manager, &'static time::Manager<'static>)> {
    let users_manager = Box::leak(Box::new(users::Manager::new()));
    let time_manager = Box::leak(Box::new(time::Manager::new(
        &drivers_std::devices::TimeDevice,
    )?));
    Ok((users_manager, time_manager))
}

pub(super) fn open_disk(path: &Path) -> std::io::Result<&'static FileDrive> {
    Ok(Box::leak(Box::new(FileDrive::open(path)?)))
}

/// Mounts the existing disk at `path`. The error is the message for the user.
pub(super) fn mount_disk(
    path: &Path,
    drive: &'static FileDrive,
) -> Result<little_fs::FileSystem, String> {
    little_fs::mount_disk(drive, little_fs::Options::new(256))
        .and_then(|file_system| {
            drivers_shared::root_file_system::check_root(&file_system)?;
            Ok(file_system)
        })
        .map_err(|error| {
            let advice = match error {
                io_error::Kind::CorruptData | io_error::Kind::InvalidArgument => {
                    "It is damaged, or a different version of Xila wrote it. To start a new installation, use another disk path. The files of this disk are not in the new installation"
                }
                _ => "Its data can be intact: do not delete it",
            };
            format!(
                "Cannot mount the disk {} ({error}). The disk is not changed. {advice}.",
                path.display()
            )
        })
}

pub(super) async fn initialize_file_system(
    task_manager: &'static task::Manager,
    users_manager: &'static users::Manager,
    time_manager: &'static time::Manager<'static>,
    root: little_fs::FileSystem,
) -> io_error::Result<&'static VirtualFileSystem> {
    Ok(Box::leak(Box::new(virtual_file_system::initialize(
        task_manager,
        users_manager,
        time_manager,
        root,
        drivers_shared::standard_devices::node_generation(&drivers_shared::devices::RandomDevice)
            .await?,
    )?)))
}

pub(super) async fn mount_device_file_system(
    file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
) -> io_error::Result<()> {
    file_system
        .mount_file_system(
            xila::memory_file_system::FileSystem::new(),
            xila::file_system::Path::DEVICES,
            task,
        )
        .await
}

const STANDARD_INPUT: &str = "/devices/standard_io/input";
const STANDARD_OUTPUT: &str = "/devices/standard_io/output";
const STANDARD_ERROR: &str = "/devices/standard_io/error";

type DeviceMount = (&'static str, &'static dyn CharacterDevice);

const STANDARD_DEVICES: [DeviceMount; 4] = [
    (STANDARD_INPUT, &drivers_std::console::StandardInDevice),
    (STANDARD_OUTPUT, &drivers_std::console::StandardOutDevice),
    (STANDARD_ERROR, &drivers_std::console::StandardErrorDevice),
    ("/devices/time/clock", &drivers_std::devices::TimeDevice),
];

pub(super) const RANDOM_DEVICE: DeviceMount = (
    "/devices/random/source",
    &drivers_shared::devices::RandomDevice,
);
pub(super) const NULL_DEVICE: DeviceMount =
    ("/devices/standard_io/null", &drivers_core::NullDevice);
pub(super) const HASH_DEVICE: DeviceMount = ("/devices/compute/hasher", &drivers_core::HashDevice);

/// Mounts the four standard devices first, in this order: input, output,
/// error and clock. Then mounts the additional devices in the given order.
/// Only root can open the input. A session gets it as an open file.
pub(super) async fn mount_devices(
    file_system: &VirtualFileSystem,
    task: task::TaskIdentifier,
    additional_devices: &[DeviceMount],
) -> io_error::Result<()> {
    for &(path, device) in STANDARD_DEVICES.iter().chain(additional_devices) {
        let permissions = if path == STANDARD_INPUT {
            Permissions::USER_READ_WRITE
        } else {
            Permissions::DEVICE_DEFAULT
        };
        // A second call mounts the standard devices again.
        let _ = file_system.remove(task, path).await;
        file_system
            .mount_static_with_permissions(
                task,
                path,
                ItemStatic::CharacterDevice(device),
                permissions,
            )
            .await?;
    }
    Ok(())
}

pub(super) fn set_default_environment(
    task_manager: &task::Manager,
    task: task::TaskIdentifier,
) -> task::Result<()> {
    task_manager.set_environment_variable(task, "PATH", "/applications/executables")?;
    task_manager.set_environment_variable(task, "Host", "xila")
}

pub(super) async fn open_standard_streams(
    file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
    context: &'static ExecutableContext,
) -> executable::Result<Standard<'static>> {
    Standard::open(
        &STANDARD_INPUT,
        &STANDARD_OUTPUT,
        &STANDARD_ERROR,
        task,
        file_system,
        context,
    )
    .await
}

/// Keeps the recent log lines. The host has the memory for a large ring.
#[cfg(feature = "log-ring")]
pub fn install_log_ring() {
    static LOG_RING: drivers_shared::log_ring::RingBuffer<{ 64 * 1024 }> =
        drivers_shared::log_ring::RingBuffer::new();
    drivers_shared::log_ring::install(&LOG_RING);
}
