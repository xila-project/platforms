//! A byte-addressed block device over storage that transfers whole 512-byte
//! sectors, such as an SD card.
//!
//! [`SectorBlockDevice`] implements the Core [`DirectBlockDevice`] trait. It
//! accepts reads and writes at any byte position and length, and splits each of
//! them into sector transfers. A write that does not cover a whole sector reads
//! the sector first and writes it back with the new bytes (read-modify-write).
//!
//! - **Bounded memory.** The device holds one 512-byte sector buffer. No
//!   transfer allocates memory, whatever its length.
//! - **Last sector.** The buffer keeps the sector of the last partial read. The
//!   next partial transfer in the same sector does not read the storage again.
//!   LittleFS reads a directory in many small steps. A write to this sector makes
//!   the buffer invalid, because LittleFS reads each commit again to check it.
//! - **Blocking calls.** Every operation finishes before it returns, as in the
//!   flash partition device of the firmware. Core's LittleFS calls the device
//!   from C callbacks that cannot suspend.
//! - **Exclusive access.** One operation runs at a time. A second caller gets
//!   [`Kind::ResourceBusy`] instead of waiting, and no lock disables
//!   interrupts while a sector transfers.
//! - **Erase.** An SD card erases internally, so the `ERASE` command succeeds
//!   without touching the card. The contents of an erased range are
//!   unspecified: they stay as they were until the next write.
//! - **Blocks.** The device reports blocks of [`BLOCK_SIZE`] bytes (eight
//!   sectors) to the file system. Reads and writes stay byte-addressed and
//!   reach every sector.
//!
//! # Block size
//!
//! LittleFS finds free blocks with a lookahead bitmap. When the bitmap is
//! used up, LittleFS reads the complete file tree, one read for each block in
//! use, to fill the bitmap for the next window. Core's LittleFS sizes the
//! bitmap from the cache: a 512-byte cache gives a window of 4096 blocks.
//! With 512-byte blocks, the window is 2 MiB, and each 2 MiB of new data
//! reads the complete file tree again. With 4096-byte blocks, the window is
//! 16 MiB and the tree has eight times fewer blocks, so the cost of writes on
//! a full card is approximately 64 times smaller, for the same memory. The
//! cost is up to 4 KiB of space for each file larger than the inline limit of
//! LittleFS (512 bytes with a 512-byte cache), and a copy of up to one block
//! when LittleFS appends to a block that is partly full.

use core::task::{Context, Poll};

use embassy_sync::{
    blocking_mutex::raw::CriticalSectionRawMutex,
    mutex::{Mutex, MutexGuard},
};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectBlockDevice,
    MountOperations, Size,
    block_device::{ERASE, GET_BLOCK_COUNT, GET_BLOCK_SIZE},
};
use io_error::{Kind, Result};
use shared::AnyByLayout;

/// The size of a sector in bytes: the unit of a transfer to the storage.
pub const SECTOR_SIZE: usize = 512;

/// The size of a block in bytes: the unit that the device reports to the
/// file system. See [Block size](self#block-size).
pub const BLOCK_SIZE: usize = 4096;

/// The number of sectors in a block.
const SECTORS_PER_BLOCK: u32 = (BLOCK_SIZE / SECTOR_SIZE) as u32;

/// Storage that transfers one whole sector at a time.
///
/// Both transfer functions are blocking. An implementation reports a failed
/// transfer as an [`Kind`]; the device passes it to its caller.
pub trait SectorStorage: Send {
    /// The number of sectors of the storage.
    fn sector_count(&self) -> u32;

    /// Reads the sector `index` into `sector`.
    fn read_sector(&mut self, index: u32, sector: &mut [u8; SECTOR_SIZE]) -> Result<()>;

    /// Writes `sector` to the sector `index` and waits until the storage has
    /// accepted it.
    fn write_sector(&mut self, index: u32, sector: &[u8; SECTOR_SIZE]) -> Result<()>;
}

struct State<S> {
    storage: S,
    /// The sector of a partial transfer, kept in the device so that no
    /// operation allocates.
    scratch: [u8; SECTOR_SIZE],
    /// The index of the sector in `scratch`, or [`NO_SECTOR`].
    scratch_sector: u32,
}

/// No storage has a sector with this index: the number of sectors is a `u32`.
const NO_SECTOR: u32 = u32::MAX;

impl<S: SectorStorage> State<S> {
    /// The capacity in bytes.
    fn capacity(&self) -> Size {
        Size::from(self.storage.sector_count()) * SECTOR_SIZE as Size
    }

    /// Puts the sector `index` in `scratch`, if it is not there.
    fn load(&mut self, index: u32) -> Result<()> {
        if self.scratch_sector != index {
            // A failed read can leave a part of the sector in the buffer.
            self.scratch_sector = NO_SECTOR;
            self.storage.read_sector(index, &mut self.scratch)?;
            self.scratch_sector = index;
        }
        Ok(())
    }
}

/// A byte-addressed block device over [`SectorStorage`].
pub struct SectorBlockDevice<S: SectorStorage> {
    state: Mutex<CriticalSectionRawMutex, State<S>>,
}

impl<S: SectorStorage> SectorBlockDevice<S> {
    /// Wraps `storage`.
    pub fn new(storage: S) -> Self {
        Self {
            state: Mutex::new(State {
                storage,
                scratch: [0; SECTOR_SIZE],
                scratch_sector: NO_SECTOR,
            }),
        }
    }

    fn lock(&self) -> Result<MutexGuard<'_, CriticalSectionRawMutex, State<S>>> {
        self.state.try_lock().map_err(|_| Kind::ResourceBusy)
    }

    /// The capacity in bytes.
    pub fn capacity(&self) -> Result<Size> {
        Ok(self.lock()?.capacity())
    }

    /// Reads at `position`, up to the end of the storage. Returns the number
    /// of bytes read.
    fn read_bytes(&self, buffer: &mut [u8], position: Size) -> Result<usize> {
        let mut state = self.lock()?;
        let capacity = state.capacity();
        if position > capacity {
            return Err(Kind::InvalidArgument);
        }
        // Compare in `Size`: on a 32-bit target, the bytes left on a card of
        // 4 GiB or more do not fit in `usize`.
        let length = (buffer.len() as Size).min(capacity - position) as usize;
        let buffer = &mut buffer[..length];

        let mut done = 0;
        while done < length {
            let (sector, offset) = locate(position + done as Size);
            let count = (SECTOR_SIZE - offset).min(length - done);
            if count == SECTOR_SIZE {
                let target: &mut [u8; SECTOR_SIZE] =
                    (&mut buffer[done..done + SECTOR_SIZE]).try_into().unwrap();
                state.storage.read_sector(sector, target)?;
            } else {
                state.load(sector)?;
                buffer[done..done + count].copy_from_slice(&state.scratch[offset..offset + count]);
            }
            done += count;
        }
        Ok(length)
    }

    /// Writes all of `buffer` at `position`. The whole range must lie inside
    /// the storage.
    fn write_bytes(&self, buffer: &[u8], position: Size) -> Result<usize> {
        let mut state = self.lock()?;
        let capacity = state.capacity();
        if position > capacity || buffer.len() as Size > capacity - position {
            return Err(Kind::InvalidArgument);
        }

        let mut done = 0;
        while done < buffer.len() {
            let (sector, offset) = locate(position + done as Size);
            let count = (SECTOR_SIZE - offset).min(buffer.len() - done);
            if count == SECTOR_SIZE {
                let source: &[u8; SECTOR_SIZE] =
                    (&buffer[done..done + SECTOR_SIZE]).try_into().unwrap();
                if state.scratch_sector == sector {
                    state.scratch_sector = NO_SECTOR;
                }
                state.storage.write_sector(sector, source)?;
            } else {
                state.load(sector)?;
                // LittleFS reads each commit again to check it. This read must
                // come from the storage, so a write never leaves a valid buffer.
                state.scratch_sector = NO_SECTOR;
                let State {
                    storage, scratch, ..
                } = &mut *state;
                scratch[offset..offset + count].copy_from_slice(&buffer[done..done + count]);
                storage.write_sector(sector, scratch)?;
            }
            done += count;
        }
        Ok(buffer.len())
    }
}

/// The sector that holds `position`, and the offset of `position` in it.
fn locate(position: Size) -> (u32, usize) {
    (
        (position / SECTOR_SIZE as Size) as u32,
        (position % SECTOR_SIZE as Size) as usize,
    )
}

impl<S: SectorStorage> DirectBaseOperations for SectorBlockDevice<S> {
    fn read(&self, _: &mut Context<'_>, buffer: &mut [u8], position: Size) -> Poll<Result<usize>> {
        file_system::ready(|| self.read_bytes(buffer, position))
    }

    fn write(&self, _: &mut Context<'_>, buffer: &[u8], position: Size) -> Poll<Result<usize>> {
        file_system::ready(|| self.write_bytes(buffer, position))
    }

    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<Result<()>> {
        file_system::ready(|| match command {
            GET_BLOCK_SIZE::IDENTIFIER => {
                *GET_BLOCK_SIZE::cast_output(output)? = BLOCK_SIZE as u32;
                Ok(())
            }
            GET_BLOCK_COUNT::IDENTIFIER => {
                // The sectors after the last whole block are not in a block.
                *GET_BLOCK_COUNT::cast_output(output)? =
                    Size::from(self.lock()?.storage.sector_count() / SECTORS_PER_BLOCK);
                Ok(())
            }
            ERASE::IDENTIFIER => {
                let range = ERASE::cast_input(input)?;
                let capacity = self.capacity()?;
                if range.position > capacity || range.size > capacity - range.position {
                    return Err(Kind::InvalidArgument);
                }
                Ok(())
            }
            _ => Err(Kind::Unsupported),
        })
    }
}

impl<S: SectorStorage> MountOperations for SectorBlockDevice<S> {}
impl<S: SectorStorage> DirectBlockDevice for SectorBlockDevice<S> {}

#[cfg(test)]
mod tests {
    use alloc::{boxed::Box, vec, vec::Vec};
    use core::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use file_system::DirectSynchronousOperations;

    /// Sectors in memory. It counts the transfers and can fail on demand.
    struct MemoryStorage {
        data: Vec<u8>,
        reads: &'static AtomicUsize,
        writes: &'static AtomicUsize,
        fail_sector: Option<u32>,
    }

    impl MemoryStorage {
        fn new(sectors: u32) -> Self {
            Self {
                data: vec![0; sectors as usize * SECTOR_SIZE],
                reads: Box::leak(Box::new(AtomicUsize::new(0))),
                writes: Box::leak(Box::new(AtomicUsize::new(0))),
                fail_sector: None,
            }
        }
    }

    impl SectorStorage for MemoryStorage {
        fn sector_count(&self) -> u32 {
            (self.data.len() / SECTOR_SIZE) as u32
        }

        fn read_sector(&mut self, index: u32, sector: &mut [u8; SECTOR_SIZE]) -> Result<()> {
            if self.fail_sector == Some(index) {
                return Err(Kind::InputOutput);
            }
            self.reads.fetch_add(1, Ordering::SeqCst);
            let start = index as usize * SECTOR_SIZE;
            sector.copy_from_slice(&self.data[start..start + SECTOR_SIZE]);
            Ok(())
        }

        fn write_sector(&mut self, index: u32, sector: &[u8; SECTOR_SIZE]) -> Result<()> {
            if self.fail_sector == Some(index) {
                return Err(Kind::InputOutput);
            }
            self.writes.fetch_add(1, Ordering::SeqCst);
            let start = index as usize * SECTOR_SIZE;
            self.data[start..start + SECTOR_SIZE].copy_from_slice(sector);
            Ok(())
        }
    }

    fn pattern(length: usize, seed: u8) -> Vec<u8> {
        (0..length)
            .map(|index| (index as u8).wrapping_mul(31).wrapping_add(seed))
            .collect()
    }

    #[test]
    fn whole_sector_write_does_not_read_first() {
        let storage = MemoryStorage::new(8);
        let (reads, writes) = (storage.reads, storage.writes);
        let device = SectorBlockDevice::new(storage);
        let data = pattern(2 * SECTOR_SIZE, 1);

        device.write_sync(&data, SECTOR_SIZE as Size).unwrap();

        assert_eq!(reads.load(Ordering::SeqCst), 0);
        assert_eq!(writes.load(Ordering::SeqCst), 2);
        let mut back = vec![0; data.len()];
        assert_eq!(
            device.read_sync(&mut back, SECTOR_SIZE as Size),
            Ok(back.len())
        );
        assert_eq!(back, data);
    }

    #[test]
    fn partial_write_keeps_the_rest_of_the_sector() {
        let device = SectorBlockDevice::new(MemoryStorage::new(4));
        let first = pattern(2 * SECTOR_SIZE, 7);
        device.write_sync(&first, 0).unwrap();

        // Crosses the sector boundary at 512 and starts and ends inside sectors.
        let patch = pattern(100, 200);
        device.write_sync(&patch, 480).unwrap();

        let mut expected = first.clone();
        expected[480..580].copy_from_slice(&patch);
        let mut back = vec![0; 2 * SECTOR_SIZE];
        device.read_sync(&mut back, 0).unwrap();
        assert_eq!(back, expected);
    }

    #[test]
    fn small_transfers_in_one_sector_read_it_one_time() {
        let mut storage = MemoryStorage::new(4);
        storage.data = pattern(4 * SECTOR_SIZE, 5);
        let mut expected = storage.data.clone();
        let (reads, writes) = (storage.reads, storage.writes);
        let device = SectorBlockDevice::new(storage);
        let read = |position: usize| {
            let mut back = [0; 16];
            device.read_sync(&mut back, position as Size).unwrap();
            back
        };

        // LittleFS reads a directory backward in steps of 16 bytes.
        for position in (0..SECTOR_SIZE).step_by(16).rev() {
            assert_eq!(read(position), expected[position..position + 16]);
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);

        // A small write uses the buffer. The next read comes from the storage.
        device.write_sync(&[1; 8], 4).unwrap();
        expected[4..12].fill(1);
        assert_eq!(writes.load(Ordering::SeqCst), 1);
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(read(0), expected[..16]);
        assert_eq!(reads.load(Ordering::SeqCst), 2);

        // A write of the whole sector makes the buffer invalid.
        device.write_sync(&[2; SECTOR_SIZE], 0).unwrap();
        assert_eq!(read(0), [2; 16]);
        assert_eq!(reads.load(Ordering::SeqCst), 3);
        // Another whole sector does not.
        device.write_sync(&[3; SECTOR_SIZE], 512).unwrap();
        assert_eq!(read(0), [2; 16]);
        assert_eq!(reads.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_failed_transfer_does_not_leave_its_data_in_the_buffer() {
        /// Reads a counter and fails each write.
        struct FailingWrites(u8);
        impl SectorStorage for FailingWrites {
            fn sector_count(&self) -> u32 {
                1
            }
            fn read_sector(&mut self, _: u32, sector: &mut [u8; SECTOR_SIZE]) -> Result<()> {
                self.0 += 1;
                sector.fill(self.0);
                Ok(())
            }
            fn write_sector(&mut self, _: u32, _: &[u8; SECTOR_SIZE]) -> Result<()> {
                Err(Kind::InputOutput)
            }
        }
        let device = SectorBlockDevice::new(FailingWrites(0));
        let mut back = [0; 4];
        device.read_sync(&mut back, 0).unwrap();
        assert_eq!(back, [1; 4]);
        assert_eq!(device.write_sync(&[9; 4], 0), Err(Kind::InputOutput));
        device.read_sync(&mut back, 0).unwrap();
        assert_eq!(back, [2; 4]);
    }

    #[test]
    fn unaligned_read_spans_sectors() {
        let device = SectorBlockDevice::new(MemoryStorage::new(4));
        let data = pattern(4 * SECTOR_SIZE, 3);
        device.write_sync(&data, 0).unwrap();

        let mut back = vec![0; 1300];
        assert_eq!(device.read_sync(&mut back, 700), Ok(1300));
        assert_eq!(back, &data[700..2000]);
    }

    #[test]
    fn read_stops_at_the_end_of_the_storage() {
        let device = SectorBlockDevice::new(MemoryStorage::new(2));
        let capacity = device.capacity().unwrap();
        assert_eq!(capacity, 1024);

        let mut back = [0u8; 64];
        assert_eq!(device.read_sync(&mut back, capacity - 10), Ok(10));
        assert_eq!(device.read_sync(&mut back, capacity), Ok(0));
        assert_eq!(
            device.read_sync(&mut back, capacity + 1),
            Err(Kind::InvalidArgument)
        );
    }

    /// Sectors that read as zeros and accept no write: a large card without
    /// the memory for it.
    struct EmptyStorage(u32);

    impl SectorStorage for EmptyStorage {
        fn sector_count(&self) -> u32 {
            self.0
        }

        fn read_sector(&mut self, _: u32, sector: &mut [u8; SECTOR_SIZE]) -> Result<()> {
            sector.fill(0);
            Ok(())
        }

        fn write_sector(&mut self, _: u32, _: &[u8; SECTOR_SIZE]) -> Result<()> {
            Err(Kind::PermissionDenied)
        }
    }

    #[test]
    fn read_on_a_card_larger_than_4_gibibytes_is_complete() {
        // 8 GiB: the bytes left after a position below 4 GiB exceed `u32`.
        let device = SectorBlockDevice::new(EmptyStorage(16 * 1024 * 1024));
        assert_eq!(device.capacity().unwrap(), 8 * 1024 * 1024 * 1024);

        let mut back = [0xFFu8; 1000];
        assert_eq!(device.read_sync(&mut back, 0), Ok(back.len()));
        assert_eq!(device.read_sync(&mut back, 700), Ok(back.len()));
        assert_eq!(
            device.read_sync(&mut back, device.capacity().unwrap() - 10),
            Ok(10)
        );
        assert_eq!(back[..10], [0; 10]);
    }

    #[test]
    fn write_beyond_the_end_changes_nothing() {
        let storage = MemoryStorage::new(2);
        let writes = storage.writes;
        let device = SectorBlockDevice::new(storage);

        let data = [0xAA; 64];
        assert_eq!(
            device.write_sync(&data, device.capacity().unwrap() - 10),
            Err(Kind::InvalidArgument)
        );
        assert_eq!(
            device.write_sync(&data, device.capacity().unwrap() + 1),
            Err(Kind::InvalidArgument)
        );
        assert_eq!(writes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn storage_errors_reach_the_caller() {
        let mut storage = MemoryStorage::new(4);
        storage.fail_sector = Some(2);
        let device = SectorBlockDevice::new(storage);

        let mut back = [0u8; 16];
        assert_eq!(
            device.read_sync(&mut back, 2 * SECTOR_SIZE as Size),
            Err(Kind::InputOutput)
        );
        assert_eq!(
            device.write_sync(&back, 2 * SECTOR_SIZE as Size),
            Err(Kind::InputOutput)
        );
        // Another sector still works.
        assert_eq!(device.write_sync(&back, 0), Ok(16));
    }

    #[test]
    fn reports_geometry() {
        // Two whole blocks and three more sectors.
        let device = SectorBlockDevice::new(MemoryStorage::new(19));
        assert_eq!(device.get_block_size(), Ok(BLOCK_SIZE as u32));
        assert_eq!(device.get_block_count(), Ok(2));
        assert_eq!(device.capacity().unwrap(), 19 * SECTOR_SIZE as Size);
    }

    #[test]
    fn erase_keeps_the_data_and_checks_the_range() {
        let device = SectorBlockDevice::new(MemoryStorage::new(2));
        let data = pattern(SECTOR_SIZE, 9);
        device.write_sync(&data, 0).unwrap();

        assert_eq!(device.erase(0, SECTOR_SIZE as Size), Ok(()));
        assert_eq!(
            device.erase(0, device.capacity().unwrap() + 1),
            Err(Kind::InvalidArgument)
        );

        let mut back = vec![0; SECTOR_SIZE];
        device.read_sync(&mut back, 0).unwrap();
        assert_eq!(back, data);
    }

    #[test]
    fn unknown_commands_are_unsupported() {
        let device = SectorBlockDevice::new(MemoryStorage::new(1));
        let unknown = ControlCommandIdentifier::new_read::<(), u32>(b'Z', 99);
        assert_eq!(
            device.control_sync(unknown, AnyByLayout::NONE, AnyByLayout::NONE),
            Err(Kind::Unsupported)
        );
    }

    mod shared_contract {
        use super::*;

        file_system::implement_block_device_tests!(SectorBlockDevice::new(MemoryStorage::new(16)));
    }
}
