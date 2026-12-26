use drivers_wasm::devices::DriveDevice;
use xila::{authentication, little_fs};

/// Seeded and existing disks are already formatted. Errors never authorize erasure.
///
/// A disk with another record format gives an error here, so that the page can
/// offer to rebuild it.
pub fn mount(drive: &'static DriveDevice) -> xila::io_error::Result<little_fs::FileSystem> {
    let file_system = little_fs::mount_disk(drive, little_fs::Options::new(256))?;
    drivers_shared::root_file_system::check_root(&file_system)?;
    Ok(file_system)
}

pub async fn initialize_users(
    context: &authentication::Context<'_>,
    _new_disk: bool,
) -> authentication::Result<()> {
    authentication::seed::initialize_seeded(context).await
}
