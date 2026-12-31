//! The device files of a product.

use alloc::{boxed::Box, string::String};

use drivers_peripherals::{DeviceClass, PeripheralDevice, power::PowerHandle};
use peripherals::power::PowerController;
use xila::{
    file_system::{CharacterDevice, Path, Permissions},
    io_error::{Kind, Result},
    log,
    users::{GroupIdentifier, names::SUDO_GROUP_IDENTIFIER},
    virtual_file_system::{ItemStatic, hierarchy::ignore_already_exists_error},
};

use crate::{Managers, Start};

enum Source {
    Ready(&'static dyn CharacterDevice),
    Open(Box<dyn FnOnce() -> core::result::Result<&'static dyn CharacterDevice, String>>),
}

/// A device file: its path, its driver, and who can open it.
pub struct Device {
    pub(crate) directory: &'static str,
    pub(crate) name: &'static str,
    source: Source,
    pub(crate) group: Option<GroupIdentifier>,
    pub(crate) permissions: Permissions,
}

impl Device {
    /// A device that root owns and that each user can open.
    pub fn new(path: &'static str, device: &'static dyn CharacterDevice) -> Self {
        Self::with_source(path, Source::Ready(device))
    }

    /// A device that can be absent. `open` runs at the start. If it fails, the log
    /// gives the reason and the system starts without the device.
    pub fn optional(
        path: &'static str,
        open: impl FnOnce() -> core::result::Result<&'static dyn CharacterDevice, String> + 'static,
    ) -> Self {
        Self::with_source(path, Source::Open(Box::new(open)))
    }

    /// A peripheral, in the directory and with the access of its class.
    pub fn peripheral<H: DeviceClass>(name: &'static str, handle: H) -> Self {
        Self {
            directory: H::DIRECTORY.as_str(),
            name,
            source: Source::Ready(Box::leak(Box::new(PeripheralDevice::new(handle)))),
            group: H::GROUP,
            permissions: H::PERMISSIONS,
        }
    }

    /// The power device. A shutdown uses it last, and fails without it. Only root and the sudo group can
    /// open it, and so request a restart.
    pub fn power(controller: impl PowerController + Send + 'static) -> Self {
        let device = Box::leak(Box::new(PeripheralDevice::new(PowerHandle::new(
            controller,
        ))));
        Self::new(xila::lifecycle::POWER_DEVICE_PATH, device).for_administrators()
    }

    /// The recent log lines. The product installs the ring first. The sudo group can
    /// read them.
    #[cfg(feature = "log-ring")]
    pub fn log() -> Self {
        use drivers_shared::log_ring::{LOG_PATH, LogDevice};

        Self::new(LOG_PATH, &LogDevice).access(
            Some(SUDO_GROUP_IDENTIFIER),
            Permissions::from_octal(0o640).unwrap(),
        )
    }

    /// Only root and the sudo group can open the device.
    pub fn for_administrators(self) -> Self {
        self.access(
            Some(SUDO_GROUP_IDENTIFIER),
            Permissions::from_octal(0o660).unwrap(),
        )
    }

    /// Changes who can open the device. Without a group, the group is the one of root.
    pub fn access(mut self, group: Option<GroupIdentifier>, permissions: Permissions) -> Self {
        self.group = group;
        self.permissions = permissions;
        self
    }

    fn with_source(path: &'static str, source: Source) -> Self {
        let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
        Self {
            directory,
            name,
            source,
            group: None,
            permissions: Permissions::DEVICE_DEFAULT,
        }
    }
}

/// Mounts `device` and creates its directory.
pub(crate) async fn mount(start: Start, device: Device) -> Result<()> {
    let Managers {
        virtual_file_system,
        task,
        ..
    } = *start;
    let directory = Path::from_str(device.directory);
    let path = directory.join(device.name).ok_or(Kind::InvalidPath)?;
    let driver = match device.source {
        Source::Ready(driver) => driver,
        Source::Open(open) => match open() {
            Ok(driver) => driver,
            Err(reason) => {
                log::warning!("{path}: not available: {reason}");
                return Ok(());
            }
        },
    };
    ignore_already_exists_error(virtual_file_system.create_directory(task, &directory).await)?;
    virtual_file_system
        .mount_static_with_access(
            task,
            &path,
            ItemStatic::CharacterDevice(driver),
            device.group,
            device.permissions,
        )
        .await
}
