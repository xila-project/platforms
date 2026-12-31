//! The devices that each product mounts in `/devices`.

use alloc::boxed::Box;
use drivers_peripherals::{PeripheralDevice, power::PowerHandle};
use file_system::{CharacterDevice, DirectBaseOperations, Permissions};
use peripherals::power::PowerController;
use task::TaskIdentifier;
use users::names::SUDO_GROUP_IDENTIFIER;
use virtual_file_system::{ItemStatic, VirtualFileSystem};

/// Reads the number of this start, which `virtual_file_system::initialize` takes.
pub async fn node_generation(random: &impl DirectBaseOperations) -> io_error::Result<u32> {
    let mut number = [0; 4];
    core::future::poll_fn(|context| random.read(context, &mut number, 0)).await?;
    Ok(u32::from_le_bytes(number))
}

/// Mounts the standard devices in a new `/devices` file system. A product with one
/// console gives its output for `error` too.
pub async fn mount_standard_devices(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    input: &'static dyn CharacterDevice,
    output: &'static dyn CharacterDevice,
    error: &'static dyn CharacterDevice,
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
            error,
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

/// Mounts the power device for root and the sudo group only. These users can
/// therefore request a restart through the lifecycle subsystem, which opens
/// the device at `path`.
///
/// The node has its final group and permissions at the mount. The group does
/// not need to exist yet: a product can mount the device before it loads the
/// accounts.
pub async fn mount_power_device(
    virtual_file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    path: &str,
    controller: impl PowerController + Send + 'static,
) {
    let device = Box::leak(Box::new(PeripheralDevice::new(PowerHandle::new(
        controller,
    ))));
    virtual_file_system
        .mount_static_with_access(
            task,
            path,
            ItemStatic::CharacterDevice(device),
            Some(SUDO_GROUP_IDENTIFIER),
            Permissions::from_octal(0o660).unwrap(),
        )
        .await
        .expect("Failed to mount the power device");
}
