//! Over-the-air firmware update (`firmware-update` feature).
//!
//! The board needs the ESP-IDF bootloader with application rollback, an
//! `ota` data partition, two OTA application partitions (decision 0073) and
//! the `update-floors` partition (decision 0075). [`mount`] finds them,
//! confirms the running firmware and then mounts `/devices/system/firmware`
//! for root only. The [`FirmwareExecutable`] (`firmware install`) streams an
//! update to it.
//!
//! The root key comes from `XILA_FIRMWARE_ROOT_PUBLIC_KEY` at build time, in
//! the suite-tagged text form of `root.pub`. Without it the firmware does not
//! mount the device. `XILA_FIRMWARE_SECURITY_VERSION` gives the security
//! version of this firmware (0 when it is not set): the device refuses an
//! update with a lower one. The build script refuses invalid values of both.

use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use core::num::NonZeroUsize;
use esp_bootloader_esp_idf::partitions::{PARTITION_TABLE_MAX_LEN, read_partition_table};
use firmware_update::{
    Error,
    device::{ACTIVATE, BEGIN, DEVICE_PATH, FINISH, FirmwareDevice, begin_request, header},
};
use firmware_update_backend::{
    Backend, Configuration, MAXIMUM_ROOT_LENGTH, METADATA_LENGTH, SECTOR_SIZE,
    esp_idf::{EspIdfSlot, FLOORS_SUBTYPE, FLOORS_TYPE, Flash, Layout},
};
use verification::{MAX_SIGNATURE_BYTES, Sha256Verifier};
use xila::{
    executable::{ExecutableTrait, MainFuture, Standard},
    file_system::{AccessFlags, Permissions},
    log, task,
    virtual_file_system::{
        File, ItemStatic, VirtualFileSystem, hierarchy::ignore_already_exists_error,
    },
};

use crate::flash::{self, SharedFlash};

/// Security version of this firmware.
const SECURITY_VERSION: u32 = match option_env!("XILA_FIRMWARE_SECURITY_VERSION") {
    None => 0,
    Some(version) => match u32::from_str_radix(version, 10) {
        Ok(version) => version,
        Err(_) => panic!("XILA_FIRMWARE_SECURITY_VERSION must be a 32-bit unsigned integer"),
    },
};

/// Partition types and subtypes of ESP-IDF.
const APP: u8 = 0x00;
const DATA: u8 = 0x01;
const OTA_DATA: u8 = 0x00;
/// Subtypes `ota_0` to `ota_15`.
const OTA_APPLICATIONS: core::ops::Range<u8> = 0x10..0x20;

/// Size of the `ota` data partition and of `update-floors`: two sectors.
const STATE_LENGTH: u32 = 2 * SECTOR_SIZE;

/// The shared flash, limited to the ranges that the update writes: the
/// partition that does not run, the `ota` data partition and
/// `update-floors`.
struct UpdateFlash {
    flash: &'static SharedFlash,
    /// Start and end of each range.
    ranges: [(u32, u32); 3],
}

impl UpdateFlash {
    fn check(&self, address: u32, length: usize) -> Result<(), Error> {
        let end = u32::try_from(length)
            .ok()
            .and_then(|length| address.checked_add(length))
            .ok_or(Error::Geometry)?;
        self.ranges
            .iter()
            .any(|(start, limit)| address >= *start && end <= *limit)
            .then_some(())
            .ok_or(Error::Geometry)
    }
}

impl Flash for UpdateFlash {
    fn erase(&mut self, address: u32, length: u32) -> Result<(), Error> {
        self.check(address, length as usize)?;
        // SAFETY: `check` keeps the range inside a partition that the running
        // firmware does not map.
        self.flash
            .lock(|flash| unsafe { flash.borrow_mut().erase(address, address + length) })
            .map_err(|_| Error::Storage)
    }

    fn write(&mut self, address: u32, bytes: &[u8]) -> Result<(), Error> {
        self.check(address, bytes.len())?;
        // SAFETY: as in `erase`.
        self.flash
            .lock(|flash| unsafe { flash::write(&mut flash.borrow_mut(), address, bytes) })
            .map_err(|_| Error::Storage)
    }

    fn read(&mut self, address: u32, bytes: &mut [u8]) -> Result<(), Error> {
        self.check(address, bytes.len())?;
        self.flash
            .lock(|flash| flash::read(&mut flash.borrow_mut(), address, bytes))
            .map_err(|_| Error::Storage)
    }
}

/// Reads the partition table: the partitions of the update and the SHA-256
/// of the table bytes, which the update manifest names.
fn find_layout(flash: &'static SharedFlash) -> Result<(Layout, [u8; 32]), &'static str> {
    let mut table = vec![0u8; PARTITION_TABLE_MAX_LEN];
    let layout = flash.lock(|driver| {
        let table = read_partition_table(&mut driver.borrow_mut(), &mut table)
            .map_err(|_| "cannot read the partition table")?;
        let booted = table
            .booted_partition()
            .ok()
            .flatten()
            .ok_or("cannot find the running partition")?;
        let (mut slots, mut slot, mut boot_state, mut floors) = (0, None, None, None);
        for entry in table.iter() {
            let range = (entry.offset(), entry.len());
            match (entry.raw_type(), entry.raw_subtype()) {
                (APP, subtype) if OTA_APPLICATIONS.contains(&subtype) => {
                    slots += 1;
                    if entry.offset() != booted.offset() {
                        slot = Some((range, u32::from(subtype - OTA_APPLICATIONS.start)));
                    }
                }
                (DATA, OTA_DATA) => boot_state = Some(range),
                (FLOORS_TYPE, FLOORS_SUBTYPE) => floors = Some(range),
                _ => {}
            }
        }
        if slots != 2
            || booted.raw_type() != APP
            || !OTA_APPLICATIONS.contains(&booted.raw_subtype())
        {
            return Err("the firmware does not run from one of two OTA partitions");
        }
        let ((slot_offset, slot_length), slot_number) = slot.ok_or("no second OTA partition")?;
        let boot_state = boot_state
            .filter(|(_, length)| *length == STATE_LENGTH)
            .ok_or("no ota data partition of two sectors")?;
        let floors = floors
            .filter(|(_, length)| *length == STATE_LENGTH)
            .ok_or("no update-floors partition of two sectors")?;
        if [slot_offset, slot_length, boot_state.0, floors.0]
            .iter()
            .any(|value| !value.is_multiple_of(SECTOR_SIZE))
        {
            return Err("an update partition is not sector aligned");
        }
        Ok(Layout {
            slot_offset,
            slot_length,
            slot_number,
            boot_state: boot_state.0,
            floors: floors.0,
        })
    })?;
    let mut digest = Sha256Verifier::new();
    digest
        .update(&table)
        .map_err(|_| "cannot hash the partition table")?;
    let layout_sha256 = digest
        .finalize()
        .map_err(|_| "cannot hash the partition table")?;
    Ok((layout, layout_sha256))
}

/// Confirms the running firmware and mounts `/devices/system/firmware`.
///
/// Call it once the boot succeeded: a firmware on trial that does not reach
/// this point starts the previous slot at the next reset. A firmware that
/// cannot confirm itself does not mount the device, so that no update erases
/// the slot that the bootloader would start again.
pub(crate) async fn mount(
    flash: &'static SharedFlash,
    board: &'static str,
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
) {
    let (layout, layout_sha256) = match find_layout(flash) {
        Ok(found) => found,
        Err(error) => {
            log::warning!("Firmware update: {error}");
            return;
        }
    };
    // The build script checked the key, so this fails only for a key of a
    // suite that this firmware does not verify.
    let root_key = option_env!("XILA_FIRMWARE_ROOT_PUBLIC_KEY")
        .map(|key| package_manifest::decode_public_key(key.trim()).ok_or(key));
    if let Some(Err(_)) = root_key {
        log::error!("Firmware update: unknown root key suite, firmware not confirmed");
        return;
    }
    let flash = UpdateFlash {
        flash,
        ranges: [
            (layout.slot_offset, layout.slot_offset + layout.slot_length),
            (layout.boot_state, layout.boot_state + STATE_LENGTH),
            (layout.floors, layout.floors + STATE_LENGTH),
        ],
    };
    let mut slot = EspIdfSlot::new(flash, layout);
    if let Err(error) = firmware_update_backend::Slot::confirm(&mut slot) {
        log::error!("Firmware update: cannot confirm the running firmware ({error:?})");
        return;
    }
    log::information!("Firmware update: running firmware confirmed");
    let Some(Ok(root_key)) = root_key else {
        log::information!("Firmware update: no root key in this build, device not mounted");
        return;
    };
    let backend = Backend::new(
        slot,
        Configuration {
            root_key,
            board,
            layout_sha256,
            security_version: SECURITY_VERSION,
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
    // Open the device first: only root can, so other users read no file.
    let mut device = File::open(
        virtual_file_system,
        task,
        DEVICE_PATH,
        AccessFlags::READ_WRITE.into(),
    )
    .await
    .map_err(|error| format!("cannot open {DEVICE_PATH} ({error})"))?;
    let result = async {
        let root = read(virtual_file_system, task, root, MAXIMUM_ROOT_LENGTH).await?;
        let signature = read(virtual_file_system, task, signature, MAX_SIGNATURE_BYTES).await?;
        let mut update_file =
            File::open(virtual_file_system, task, update, AccessFlags::Read.into())
                .await
                .map_err(|error| format!("cannot open {update} ({error})"))?;
        let result = stream(&mut device, &mut update_file, &root, &signature).await;
        let _ = update_file.close(virtual_file_system).await;
        result
    }
    .await;
    // Closing the device ends the stream. It never cancels an activation.
    if let Err(error) = device.close(virtual_file_system).await {
        log::error!("Firmware update: cannot close {DEVICE_PATH} ({error})");
    }
    result
}

/// Reads the file at `path`, at most `limit` bytes.
async fn read(
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
    path: &str,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let mut file = File::open(virtual_file_system, task, path, AccessFlags::Read.into())
        .await
        .map_err(|error| format!("cannot open {path} ({error})"))?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 256];
    let result = loop {
        let count = match file.read(&mut chunk).await {
            Ok(0) => break Ok(()),
            Ok(count) => count,
            Err(error) => break Err(format!("cannot read {path} ({error})")),
        };
        if bytes.len() + count > limit {
            break Err(format!("{path} is larger than {limit} bytes"));
        }
        if bytes.try_reserve(count).is_err() {
            break Err(format!("not enough memory to read {path}"));
        }
        bytes.extend_from_slice(&chunk[..count]);
    };
    let _ = file.close(virtual_file_system).await;
    result.map(|()| bytes)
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
