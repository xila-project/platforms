//! The code store at the end of the QSPI flash (decision 0096).

extern crate alloc;

use alloc::boxed::Box;

use drivers_shared::root_file_system;
use drivers_stmicroelectronics::{
    code_store::Region,
    mapped_flash::MappedFlash,
    n25q128a::N25q128a,
    partition::{self, Partition},
};
use xila::{
    code_store::{Layout, Store},
    file_system::DirectBlockDevice,
    log,
};

/// Base 2 logarithm of the size of the region: 1 MiB. One region of the memory
/// protection unit covers it, so it is a power of two.
const SIZE_BITS: u32 = 20;

type Files = Partition<MappedFlash>;
type CodeRegion = Region<Partition<MappedFlash>>;

/// Splits the flash into the part of the root file system and the code region.
pub fn split(flash: N25q128a) -> (Files, CodeRegion) {
    let flash = MappedFlash::new(flash, SIZE_BITS).expect("Cannot map the QSPI flash");
    let (address, boundary) = (flash.address(), flash.window());
    let (files, code) = partition::split(flash, boundary);
    // SAFETY: `address` is the one of the code partition. `MappedFlash` maps it
    // again after each operation and drops the cached copies of a change. After a
    // timeout the window stays closed: an access then causes a fault and never gives
    // wrong bytes. The system has one thread, and no interrupt handler uses the window.
    (files, unsafe { Region::new(code, address) })
}

/// Erases the journal of the store before the first format of the root file
/// system, so that a power cut between the two repeats both.
///
/// A flash with a file system can hold images: its region is not changed.
pub fn prepare(region: &mut CodeRegion, drive: &dyn DirectBlockDevice) {
    if matches!(root_file_system::holds_magic(drive), Ok(false))
        && let Err(error) = region.format()
    {
        log::error!("Cannot erase the journal of the code store: {error:?}");
    }
}

/// Opens the store after the mount of the root file system. A damaged store does
/// not stop the start, and nothing erases it.
pub fn open(region: CodeRegion) -> Option<&'static Store<'static>> {
    let length = region.length();
    let layout = Layout {
        // The address names the layout: a moved region does not open.
        identifier: region.address() as u32,
        start: 0,
        end: length,
    };
    match Store::open(Box::leak(Box::new(region)), layout) {
        Ok(store) => {
            log::information!("Code store ready: {length} bytes");
            Some(Box::leak(Box::new(store)))
        }
        Err(error) => {
            log::error!("Cannot open the code store: {error:?}");
            None
        }
    }
}
