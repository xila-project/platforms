//! Over-the-air firmware update (`firmware-update` feature).
//!
//! The board needs the ESP-IDF bootloader with application rollback, an
//! `ota` data partition and two OTA application partitions (decision 0073).
//! [`mount`] finds the partition that does not run, confirms the running
//! firmware and mounts `/devices/system/firmware` for root only. The
//! [`FirmwareExecutable`] (`firmware install`) streams an update to it.
//!
//! The root key comes from `XILA_FIRMWARE_ROOT_PUBLIC_KEY` at build time, in
//! the suite-tagged text form of `root.pub`. Without it the firmware does not
//! mount the device. `XILA_FIRMWARE_SECURITY_VERSION` gives the security
//! version of this firmware (0 when it is not set): the device refuses an
//! update with a lower one.

use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use core::num::NonZeroUsize;
use esp_bootloader_esp_idf::{
    ota::OtaImageState,
    ota_updater::OtaUpdater,
    partitions::{
        AppPartitionSubType, PARTITION_TABLE_MAX_LEN, PartitionType, read_partition_table,
    },
};
use firmware_update::{
    Error,
    device::{ACTIVATE, BEGIN, DEVICE_PATH, FINISH, FirmwareDevice, begin_request, header},
};
use firmware_update_backend::{Backend, Configuration, METADATA_LENGTH, SECTOR_SIZE, Slot};
use verification::Sha256Verifier;
use xila::{
    executable::{ExecutableTrait, MainFuture, Standard},
    file_system::{AccessFlags, Permissions},
    log, task,
    virtual_file_system::{
        File, ItemStatic, VirtualFileSystem, hierarchy::ignore_already_exists_error,
    },
};

use crate::flash::{self, SharedFlash};

/// The OTA application partition that does not run.
pub(crate) struct EspressifSlot {
    flash: &'static SharedFlash,
    offset: u32,
    length: u32,
    target: AppPartitionSubType,
}

impl EspressifSlot {
    /// Absolute address of `length` bytes at `offset` in the slot.
    fn address(&self, offset: u32, length: usize) -> Result<u32, Error> {
        u32::try_from(length)
            .ok()
            .and_then(|length| offset.checked_add(length))
            .filter(|end| *end <= self.length)
            .map(|_| self.offset + offset)
            .ok_or(Error::Geometry)
    }

    fn with_updater<T>(
        &mut self,
        operation: impl FnOnce(
            &mut OtaUpdater<'_, 'static>,
        ) -> Result<T, esp_bootloader_esp_idf::partitions::Error>,
    ) -> Result<T, Error> {
        let mut table = vec![0u8; PARTITION_TABLE_MAX_LEN];
        self.flash.lock(|flash| {
            let mut flash = flash.borrow_mut();
            let buffer: &mut [u8; PARTITION_TABLE_MAX_LEN] = table
                .as_mut_slice()
                .try_into()
                .map_err(|_| Error::Storage)?;
            let mut updater = OtaUpdater::new(&mut flash, buffer).map_err(|_| Error::Storage)?;
            operation(&mut updater).map_err(|_| Error::Storage)
        })
    }
}

impl Slot for EspressifSlot {
    fn capacity(&self) -> u32 {
        self.length
    }

    fn erase(&mut self, offset: u32, length: u32) -> Result<(), Error> {
        let start = self.address(offset, length as usize)?;
        // SAFETY: the range is inside the OTA partition that does not run, so
        // the running firmware maps none of it.
        self.flash
            .lock(|flash| unsafe { flash.borrow_mut().erase(start, start + length) })
            .map_err(|_| Error::Storage)
    }

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Error> {
        let address = self.address(offset, bytes.len())?;
        // SAFETY: as in `erase`.
        self.flash
            .lock(|flash| unsafe { flash::write(&mut flash.borrow_mut(), address, bytes) })
            .map_err(|_| Error::Storage)
    }

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Error> {
        let address = self.address(offset, bytes.len())?;
        self.flash
            .lock(|flash| flash::read(&mut flash.borrow_mut(), address, bytes))
            .map_err(|_| Error::Storage)
    }

    fn activate(&mut self) -> Result<(), Error> {
        let target = self.target;
        self.with_updater(|updater| {
            updater.ota_data()?.set_current_app_partition(target)?;
            updater.set_current_ota_state(OtaImageState::New)
        })
    }

    fn confirm(&mut self) -> Result<(), Error> {
        self.with_updater(|updater| {
            if updater.current_ota_state()? == OtaImageState::PendingVerify {
                updater.set_current_ota_state(OtaImageState::Valid)?;
            }
            Ok(())
        })
    }
}

/// Reads the partition table: the slot that does not run and the SHA-256 of
/// the table bytes, which the update manifest names.
fn find_slot(flash: &'static SharedFlash) -> Result<(EspressifSlot, [u8; 32]), &'static str> {
    let mut table = vec![0u8; PARTITION_TABLE_MAX_LEN];
    let (offset, length, target) = flash.lock(|driver| {
        let table = read_partition_table(&mut driver.borrow_mut(), &mut table)
            .map_err(|_| "cannot read the partition table")?;
        let booted = table
            .booted_partition()
            .ok()
            .flatten()
            .ok_or("cannot find the running partition")?;
        table
            .iter()
            .find_map(|entry| match entry.partition_type() {
                PartitionType::App(
                    subtype @ (AppPartitionSubType::Ota0 | AppPartitionSubType::Ota1),
                ) if entry.offset() != booted.offset() => {
                    Some((entry.offset(), entry.len(), subtype))
                }
                _ => None,
            })
            .ok_or("no second OTA application partition")
    })?;
    if !offset.is_multiple_of(SECTOR_SIZE) || !length.is_multiple_of(SECTOR_SIZE) {
        return Err("the OTA application partition is not sector aligned");
    }
    let mut digest = Sha256Verifier::new();
    digest
        .update(&table)
        .map_err(|_| "cannot hash the partition table")?;
    let layout = digest
        .finalize()
        .map_err(|_| "cannot hash the partition table")?;
    Ok((
        EspressifSlot {
            flash,
            offset,
            length,
            target,
        },
        layout,
    ))
}

/// Confirms the running firmware and mounts `/devices/system/firmware`.
///
/// Call it once the boot succeeded: a firmware on trial that does not reach
/// this point starts the previous slot at the next reset.
pub(crate) async fn mount(
    flash: &'static SharedFlash,
    board: &'static str,
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
) {
    let (mut slot, layout_sha256) = match find_slot(flash) {
        Ok(found) => found,
        Err(error) => {
            log::warning!("Firmware update: {error}");
            return;
        }
    };
    match slot.confirm() {
        Ok(()) => log::information!("Firmware update: running firmware confirmed"),
        Err(error) => {
            log::warning!("Firmware update: cannot confirm the running firmware ({error:?})")
        }
    }
    let Some(root_key) = option_env!("XILA_FIRMWARE_ROOT_PUBLIC_KEY") else {
        log::information!("Firmware update: no root key in this build, device not mounted");
        return;
    };
    let Some(root_key) = package_manifest::decode_public_key(root_key.trim()) else {
        log::warning!("Firmware update: invalid XILA_FIRMWARE_ROOT_PUBLIC_KEY, device not mounted");
        return;
    };
    let security_version = option_env!("XILA_FIRMWARE_SECURITY_VERSION")
        .map_or(Some(0), |version| version.parse().ok())
        .expect("XILA_FIRMWARE_SECURITY_VERSION must be a 32-bit unsigned integer");
    let backend = Backend::new(
        slot,
        Configuration {
            root_key,
            board,
            layout_sha256,
            security_version,
        },
    );
    if let Err(error) = ignore_already_exists_error(
        virtual_file_system
            .create_directory(task, &"/devices/system")
            .await,
    ) {
        log::error!("Firmware update: cannot create /devices/system ({error})");
        return;
    }
    let device = Box::leak(Box::new(FirmwareDevice::new(backend)));
    match virtual_file_system
        .mount_static_with_permissions(
            task,
            DEVICE_PATH,
            ItemStatic::CharacterDevice(device),
            Permissions::USER_READ_WRITE,
        )
        .await
    {
        Ok(()) => log::information!("Firmware update: {DEVICE_PATH} mounted"),
        Err(error) => log::error!("Firmware update: cannot mount {DEVICE_PATH} ({error})"),
    }
}

const USAGE: &str = "Usage: firmware install ROOT SIGNATURE UPDATE\n";

/// Bytes sent to the device at once: the largest write that the backend
/// accepts.
const CHUNK: usize = firmware_update_backend::MAXIMUM_CHUNK_SIZE as usize;

/// `firmware install ROOT SIGNATURE UPDATE`: sends `root.json`, its signature
/// and a signed update file to `/devices/system/firmware`, then activates the
/// new firmware for the next start.
pub(crate) struct FirmwareExecutable;

impl ExecutableTrait for FirmwareExecutable {
    fn main(mut standard: Standard<'static>, arguments: Vec<String>) -> MainFuture {
        Box::pin(async move {
            let [command, root, signature, update] = arguments.as_slice() else {
                let _ = standard.error().write(USAGE.as_bytes()).await;
                return Err(NonZeroUsize::new(2).unwrap());
            };
            if command != "install" {
                let _ = standard.error().write(USAGE.as_bytes()).await;
                return Err(NonZeroUsize::new(2).unwrap());
            }
            let message = match install(&standard, root, signature, update).await {
                Ok(()) => "firmware: update activated, it starts at the next restart\n".into(),
                Err(error) => format!("firmware: {error}\n"),
            };
            let _ = standard.out().write(message.as_bytes()).await;
            let _ = standard.out().flush().await;
            if message.starts_with("firmware: update activated") {
                Ok(())
            } else {
                Err(NonZeroUsize::new(1).unwrap())
            }
        })
    }
}

async fn install(
    standard: &Standard<'static>,
    root: &str,
    signature: &str,
    update: &str,
) -> Result<(), String> {
    let context = standard.context;
    let virtual_file_system = context.virtual_file_system;
    let task = context.task_manager.get_current_task_identifier().await;
    let mut root_bytes = Vec::new();
    let mut signature_bytes = Vec::new();
    for (path, buffer) in [(root, &mut root_bytes), (signature, &mut signature_bytes)] {
        File::read_from_path(virtual_file_system, task, path, buffer)
            .await
            .map_err(|error| format!("cannot read {path} ({error})"))?;
    }
    let mut update_file = File::open(virtual_file_system, task, update, AccessFlags::Read.into())
        .await
        .map_err(|error| format!("cannot open {update} ({error})"))?;
    let mut device = match File::open(
        virtual_file_system,
        task,
        DEVICE_PATH,
        AccessFlags::READ_WRITE.into(),
    )
    .await
    {
        Ok(device) => device,
        Err(error) => {
            let _ = update_file.close(virtual_file_system).await;
            return Err(format!("cannot open {DEVICE_PATH} ({error})"));
        }
    };
    let result = stream(&mut device, &mut update_file, &root_bytes, &signature_bytes).await;
    let _ = update_file.close(virtual_file_system).await;
    // Closing the device ends the stream. It never cancels an activation.
    let _ = device.close(virtual_file_system).await;
    result
}

async fn stream(
    device: &mut File<'_>,
    update: &mut File<'_>,
    root: &[u8],
    signature: &[u8],
) -> Result<(), String> {
    let update_size = update
        .get_statistics()
        .await
        .map_err(|error| format!("cannot read the update size ({error})"))?
        .size;
    let mut metadata = [0u8; METADATA_LENGTH];
    metadata[..4].copy_from_slice(&(root.len() as u32).to_le_bytes());
    metadata[4..].copy_from_slice(&(signature.len() as u32).to_le_bytes());
    let size = (root.len() + signature.len()) as u64 + update_size;
    let request = begin_request(size, &metadata).map_err(|error| format!("{error}"))?;
    device
        .control(BEGIN, &request)
        .await
        .map_err(|error| format!("the device refused the update ({error})"))?;
    send(device, root).await?;
    send(device, signature).await?;
    let mut buffer = vec![0u8; CHUNK];
    loop {
        let count = update
            .read(&mut buffer)
            .await
            .map_err(|error| format!("cannot read the update ({error})"))?;
        if count == 0 {
            break;
        }
        send(device, &buffer[..count]).await?;
    }
    device
        .control(FINISH, &header())
        .await
        .map_err(|error| format!("the device refused the image ({error})"))?;
    device
        .control(ACTIVATE, &header())
        .await
        .map_err(|error| format!("cannot activate the update ({error})"))
}

async fn send(device: &mut File<'_>, mut bytes: &[u8]) -> Result<(), String> {
    while !bytes.is_empty() {
        let count = device
            .write(&bytes[..bytes.len().min(CHUNK)])
            .await
            .map_err(|error| format!("the device refused the update ({error})"))?;
        if count == 0 {
            return Err("the device accepted no bytes".into());
        }
        bytes = &bytes[count..];
    }
    Ok(())
}
