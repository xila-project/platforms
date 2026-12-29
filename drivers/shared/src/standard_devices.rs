//! The devices that each product mounts in `/devices`.

use file_system::{CharacterDevice, Permissions};
use task::TaskIdentifier;
use virtual_file_system::{ItemStatic, VirtualFileSystem};

/// Mounts the standard devices in a new `/devices` file system.
pub async fn mount_standard_devices(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    input: &'static dyn CharacterDevice,
    output: &'static dyn CharacterDevice,
    clock: &'static dyn CharacterDevice,
    random: &'static dyn CharacterDevice,
) {
    let devices: [(&str, &'static dyn CharacterDevice, Permissions); 7] = [
        (
            "/devices/standard_io/output",
            output,
            Permissions::DEVICE_DEFAULT,
        ),
        (
            "/devices/standard_io/error",
            output,
            Permissions::DEVICE_DEFAULT,
        ),
        (
            "/devices/standard_io/null",
            &drivers_core::NullDevice,
            Permissions::DEVICE_DEFAULT,
        ),
        ("/devices/time/clock", clock, Permissions::DEVICE_DEFAULT),
        (
            "/devices/random/source",
            random,
            Permissions::DEVICE_DEFAULT,
        ),
        (
            "/devices/compute/hasher",
            &drivers_core::HashDevice,
            Permissions::DEVICE_DEFAULT,
        ),
        // Only root can open the console input. A session gets it as an open file.
        (
            "/devices/standard_io/input",
            input,
            Permissions::USER_READ_WRITE,
        ),
    ];
    for &(path, device, permissions) in &devices {
        virtual_file_system
            .mount_static_with_permissions(
                task,
                path,
                ItemStatic::CharacterDevice(device),
                permissions,
            )
            .await
            .expect("Failed to mount the standard devices");
    }
}
