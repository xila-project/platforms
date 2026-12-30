//! Espressif station device and system-owned connection profile.

extern crate alloc;

mod allocation;
mod configuration;
pub(crate) mod controller;
mod device;
#[cfg(not(feature = "esp32"))]
mod key;
mod layout;
mod profile;
mod startup;

pub(crate) use allocation::internal_allocation_required;

use alloc::boxed::Box;

use embassy_sync::once_lock::OnceLock;
use esp_hal::peripherals::{TIMG0, WIFI};
use esp_radio::wifi::Interface;
use file_system::{AccessFlags, DirectCharacterDevice};
use io_error::{Kind, Result};
use network::{Manager, SET_DHCP_STATE, SET_HARDWARE_ADDRESS};
use virtual_file_system::{File, VirtualFileSystem};

use crate::memory::MemoryManager;

const MINIMUM_FREE_INTERNAL_HEAP: usize = 96 * 1024;
static INTERNAL_HEAP: OnceLock<&'static MemoryManager> = OnceLock::new();

/// Peripherals reserved by the board for Wi-Fi.
pub struct Peripherals {
    pub radio: WIFI<'static>,
    pub scheduler_timer: TIMG0<'static>,
}

/// A board's radio attachment. Emulator boards can exercise the profile and
/// unavailable-radio startup path without accessing nonexistent radio registers.
pub enum Hardware {
    Station(Peripherals),
    Unavailable,
}

/// Mounts the station device and starts the system task that owns the radio.
pub async fn initialize(
    hardware: Hardware,
    heap: &'static MemoryManager,
    task_manager: &'static task::Manager,
    file_system: &'static VirtualFileSystem,
    time_manager: &'static time::Manager<'static>,
    random_device: &'static dyn DirectCharacterDevice,
) -> Result<&'static Manager> {
    let task = task_manager.get_current_task_identifier().await;
    let station = match configuration::load(file_system, task).await {
        Ok(station) => {
            log::information!("Wi-Fi: station profile loaded");
            Some(station)
        }
        Err(Kind::NotFound) => None,
        Err(error) => {
            log::warning!("Wi-Fi: station profile rejected ({error})");
            None
        }
    };

    let Hardware::Station(peripherals) = hardware else {
        return Err(Kind::DeviceUnavailable);
    };
    let interface = Interface::try_station().ok_or(Kind::AlreadyExists)?;
    let address = interface.mac_address();
    let manager = Box::leak(Box::new(network::initialize(
        task_manager,
        file_system,
        time_manager,
        random_device,
    )));
    manager
        .mount_interface(
            task,
            "wlan0",
            device::StationDevice(interface),
            controller::StationControl(address),
            None,
        )
        .await?;

    let mut interface = File::open(
        file_system,
        task,
        configuration::INTERFACE_PATH,
        AccessFlags::Write.into(),
    )
    .await?;
    let result = async {
        interface.control(SET_HARDWARE_ADDRESS, &address).await?;
        // With the stored configuration of Core, the mount applied the
        // configuration of the interface. Without it, the station uses DHCP.
        if !network::STORES_CONFIGURATION {
            interface.control(SET_DHCP_STATE, &1u8).await?;
        }
        Ok(())
    }
    .await;
    let closed = interface.close(file_system).await;
    result.and(closed)?;

    // A task keeps the values that its closure captures until it ends, and the
    // station task needs this profile only at its start.
    let station = station.map(Box::new);
    allocation::poll_internal(
        task_manager.spawn(task, "Wi-Fi station", None, move |task| {
            controller::run(peripherals, heap, file_system, task, station)
        }),
    )
    .await
    .map_err(|_| Kind::InputOutput)?;
    #[cfg(feature = "improv")]
    crate::console::improv::initialize(file_system, task).await;
    log::information!("Wi-Fi: wlan0 registered");
    Ok(manager)
}
