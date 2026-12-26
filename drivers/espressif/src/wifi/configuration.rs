use alloc::vec;

use device::wifi::WifiClientConfiguration;
use file_system::{AccessFlags, CreateFlags, Flags, Kind, Permissions};
use io_error::Result;
use network::{GET_DHCP_STATE, SET_DHCP_STATE};
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;
use virtual_file_system::{File, VirtualFileSystem};

use super::profile::{MAXIMUM_SIZE, Secret, encode, parse, should_restart_dhcp};

pub(super) const INTERFACE_PATH: &str = "/devices/network/wlan0";

const PATH: &str = "/configuration/system/wifi.json";
const TEMPORARY: &str = "/configuration/system/.wifi-new";

// `load` has several callers. `single_copy` keeps one copy of it in the image
// (platforms#650).
#[inline(never)]
pub(super) fn load(
    file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) -> SingleCopy<impl Future<Output = Result<WifiClientConfiguration>>> {
    single_copy(load_body(file_system, task))
}

async fn load_body(
    file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) -> Result<WifiClientConfiguration> {
    let mut file = File::open(file_system, task, PATH, AccessFlags::Read.into()).await?;
    let mut contents = Secret(vec![0; MAXIMUM_SIZE + 1]);
    let result = async {
        let statistics = file.get_statistics().await?;
        if statistics.kind != Kind::File
            || statistics.user.as_u16() != 0
            || !statistics.permissions.get_group().is_empty()
            || !statistics.permissions.get_others().is_empty()
        {
            return Err(io_error::Kind::PermissionDenied);
        }
        let mut length = 0;
        while length < contents.0.len() {
            let received = file.read(&mut contents.0[length..]).await?;
            if received == 0 {
                return parse(&contents.0[..length]);
            }
            length += received;
        }
        Err(io_error::Kind::InvalidData)
    }
    .await;
    let closed = file.close(file_system).await;
    result.and_then(|station| closed.map(|()| station))
}

pub(super) async fn save(
    file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    station: &WifiClientConfiguration,
) -> Result<()> {
    let contents = encode(station)?;
    match file_system.remove(task, &TEMPORARY).await {
        Ok(()) | Err(io_error::Kind::NotFound) => (),
        Err(error) => return Err(error),
    }
    let mut file = File::open(
        file_system,
        task,
        TEMPORARY,
        Flags::new(
            AccessFlags::Write,
            Some(CreateFlags::CREATE_EXCLUSIVE),
            None,
        ),
    )
    .await?;
    let result = async {
        file.set_permissions(Permissions::USER_READ_WRITE).await?;
        let mut written = 0;
        while written < contents.0.len() {
            let count = file.write(&contents.0[written..]).await?;
            if count == 0 {
                return Err(io_error::Kind::WriteZero);
            }
            written += count;
        }
        file.flush().await
    }
    .await;
    let closed = file.close(file_system).await;
    let result = match result.and(closed) {
        Ok(()) => file_system.rename(task, &TEMPORARY, &PATH).await,
        Err(error) => Err(error),
    };
    if result.is_err() {
        let _ = file_system.remove(task, &TEMPORARY).await;
    }
    result
}

pub(super) async fn restart_dhcp(
    file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) -> Result<()> {
    let mut interface =
        File::open(file_system, task, INTERFACE_PATH, AccessFlags::Write.into()).await?;
    let result = async {
        let dhcp_state = interface.control(GET_DHCP_STATE, &()).await?;
        // An unknown flag byte is an error, as in the shell commands.
        if should_restart_dhcp(dhcp_state)? {
            interface.control(SET_DHCP_STATE, &0u8).await?;
            interface.control(SET_DHCP_STATE, &1u8).await?;
        }
        Ok(())
    }
    .await;
    let closed = interface.close(file_system).await;
    result.and(closed)
}
