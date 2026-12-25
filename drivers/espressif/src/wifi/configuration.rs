use device::wifi::WifiClientConfiguration;
use file_system::{AccessFlags, CreateFlags, Flags, Kind, Permissions};
use io_error::Result;
use network::{
    ADD_DNS_SERVER, ADD_IP_ADDRESS, ADD_ROUTE, GET_DHCP_STATE, GET_DNS_SERVER,
    GET_DNS_SERVER_COUNT, GET_IP_ADDRESS, GET_IP_ADDRESS_COUNT, GET_ROUTE, GET_ROUTE_COUNT,
    IpAddress, IpAddressAbi, IpCidr, IpCidrAbi, REMOVE_DNS_SERVER, REMOVE_IP_ADDRESS, REMOVE_ROUTE,
    Route, RouteAbi, SET_DHCP_STATE,
};
use shared::future::{SingleCopy, single_copy};
use task::TaskIdentifier;
use virtual_file_system::{File, VirtualFileSystem};

use super::profile::{MAXIMUM_SIZE, Profile, StaticAddress, should_restart_dhcp};

pub(super) const INTERFACE_PATH: &str = "/devices/network/wlan0";

const PATH: &str = "/configuration/system/wifi";
const TEMPORARY: &str = "/configuration/system/.wifi-new";

// `load` and `apply_address` have several callers. `single_copy` keeps one copy of
// each in the image (platforms#650).
#[inline(never)]
pub(super) fn load(
    file_system: &VirtualFileSystem,
    task: TaskIdentifier,
) -> SingleCopy<impl Future<Output = Result<Profile>>> {
    single_copy(load_body(file_system, task))
}

async fn load_body(file_system: &VirtualFileSystem, task: TaskIdentifier) -> Result<Profile> {
    let mut file = File::open(file_system, task, PATH, AccessFlags::Read.into()).await?;
    let mut contents = SecretBuffer([0; MAXIMUM_SIZE + 1]);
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
                return Profile::parse(&contents.0[..length]);
            }
            length += received;
        }
        Err(io_error::Kind::InvalidData)
    }
    .await;
    let closed = file.close(file_system).await;
    result.and_then(|profile| closed.map(|()| profile))
}

pub(super) async fn save(
    file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    station: &WifiClientConfiguration,
    address: Option<StaticAddress>,
) -> Result<()> {
    let mut contents = SecretBuffer([0; MAXIMUM_SIZE]);
    let length = Profile::encode(station, address, &mut contents.0)?;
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
        while written < length {
            let count = file.write(&contents.0[written..length]).await?;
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

#[inline(never)]
pub(super) fn apply_address(
    address: Option<StaticAddress>,
    interface: &mut File<'_>,
) -> SingleCopy<impl Future<Output = Result<()>>> {
    single_copy(apply_address_body(address, interface))
}

async fn apply_address_body(
    address: Option<StaticAddress>,
    interface: &mut File<'_>,
) -> Result<()> {
    if let Some(address) = address {
        interface
            .control(
                ADD_IP_ADDRESS,
                &IpCidrAbi::from(IpCidr::new_ipv4(address.address.octets(), address.prefix)),
            )
            .await?;
        interface
            .control(
                ADD_ROUTE,
                &RouteAbi::from(Route::new_default_ipv4(address.gateway.octets())),
            )
            .await?;
        interface
            .control(
                ADD_DNS_SERVER,
                &IpAddressAbi::from(IpAddress::new_ipv4(address.name_server.octets())),
            )
            .await?;
        Ok(())
    } else {
        interface.control(SET_DHCP_STATE, &1u8).await
    }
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
            apply_address(None, &mut interface).await?;
        }
        Ok(())
    }
    .await;
    let closed = interface.close(file_system).await;
    result.and(closed)
}

pub(super) async fn switch_to_dhcp(
    file_system: &VirtualFileSystem,
    task: TaskIdentifier,
    address: StaticAddress,
) -> Result<()> {
    let mut interface =
        File::open(file_system, task, INTERFACE_PATH, AccessFlags::Write.into()).await?;
    let result = async {
        // An invalid entry is not an error here, unlike in the shell commands:
        // skip it and log it once with the reason.
        let gateway = Route::new_default_ipv4(address.gateway.octets());
        for index in 0..interface.control(GET_ROUTE_COUNT, &()).await? {
            let route = interface.control(GET_ROUTE, &index).await?;
            match Route::try_from(route) {
                Ok(route) if route == gateway => {
                    interface.control(REMOVE_ROUTE, &index).await?;
                    break;
                }
                Ok(_) => (),
                Err(error) => log::warning!("Wi-Fi: skipped route ({error})"),
            }
        }
        let name_server = IpAddress::new_ipv4(address.name_server.octets());
        for index in 0..interface.control(GET_DNS_SERVER_COUNT, &()).await? {
            let server = interface.control(GET_DNS_SERVER, &index).await?;
            match IpAddress::try_from(server) {
                Ok(server) if server == name_server => {
                    interface.control(REMOVE_DNS_SERVER, &index).await?;
                    break;
                }
                Ok(_) => (),
                Err(error) => log::warning!("Wi-Fi: skipped DNS server ({error})"),
            }
        }
        let address = IpCidr::new_ipv4(address.address.octets(), address.prefix);
        for index in 0..interface.control(GET_IP_ADDRESS_COUNT, &()).await? {
            let cidr = interface.control(GET_IP_ADDRESS, &index).await?;
            match IpCidr::try_from(cidr) {
                Ok(cidr) if cidr == address => {
                    interface.control(REMOVE_IP_ADDRESS, &index).await?;
                    break;
                }
                Ok(_) => (),
                Err(error) => log::warning!("Wi-Fi: skipped address ({error})"),
            }
        }
        let dhcp_state = interface.control(GET_DHCP_STATE, &()).await?;
        // An unknown flag byte is an error, as in the shell commands.
        if !bool::try_from(dhcp_state).map_err(|_| io_error::Kind::InvalidArgument)? {
            apply_address(None, &mut interface).await?;
        }
        Ok(())
    }
    .await;
    let closed = interface.close(file_system).await;
    result.and(closed)
}

struct SecretBuffer<const LENGTH: usize>([u8; LENGTH]);

impl<const LENGTH: usize> Drop for SecretBuffer<LENGTH> {
    fn drop(&mut self) {
        for byte in &mut self.0 {
            // SAFETY: each byte is exclusively borrowed and remains live for the write.
            unsafe { core::ptr::write_volatile(byte, 0) };
        }
    }
}
