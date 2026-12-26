//! The boot state of the ESP-IDF bootloader with application rollback, and
//! the floors of the update.
//!
//! [`EspIdfSlot`] implements [`Slot`] for a flash with two OTA application
//! partitions (`ota_0` and `ota_1`), the `ota` data partition and the
//! `update-floors` partition. Decision 0075 gives the order of the flash
//! writes.
//!
//! The `ota` data partition has one 32-byte entry at the start of each of its
//! two sectors: a sequence number, a 20-byte label, a state and the CRC-32 of
//! the sequence number. The bootloader starts the slot of the entry with the
//! highest sequence number that has a correct CRC-32 and that is not
//! `Invalid` or `Aborted`. With two slots, sequence number `n` selects `ota_0`
//! when `n` is odd and `ota_1` when `n` is even.
//!
//! The `update-floors` partition has one floor record at the start of each of
//! its two sectors. The record with the highest sequence number and a correct
//! CRC-32 is the current one. A write goes to the other sector.

use crate::{Floors, SECTOR_SIZE, Slot};
use firmware_update::Error;

/// Partition type of `update-floors`: the first type that ESP-IDF leaves to
/// applications.
pub const FLOORS_TYPE: u8 = 0x40;

/// Partition subtype of `update-floors`.
pub const FLOORS_SUBTYPE: u8 = 0x00;

/// Flash with absolute addresses. Erase operations use whole sectors. Write
/// and read operations use whole 32-bit words.
pub trait Flash {
    fn erase(&mut self, address: u32, length: u32) -> Result<(), Error>;
    fn write(&mut self, address: u32, bytes: &[u8]) -> Result<(), Error>;
    fn read(&mut self, address: u32, bytes: &mut [u8]) -> Result<(), Error>;
}

/// The partitions that the update uses.
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    /// Offset of the OTA application partition that does not run.
    pub slot_offset: u32,
    /// Size of that partition.
    pub slot_length: u32,
    /// OTA number of that partition: 0 for `ota_0`, 1 for `ota_1`.
    pub slot_number: u32,
    /// Offset of the `ota` data partition (two sectors).
    pub boot_state: u32,
    /// Offset of the `update-floors` partition (two sectors).
    pub floors: u32,
}

const NEW: u32 = 0;
const PENDING_VERIFY: u32 = 1;
const VALID: u32 = 2;
const INVALID: u32 = 3;
const ABORTED: u32 = 4;

const ENTRY_LENGTH: usize = 32;
const RECORD_LENGTH: usize = 44;
const RECORD_MAGIC: [u8; 4] = *b"XUFL";
const NO_SLOT: u32 = u32::MAX;

/// CRC-32 as ESP-IDF computes it for the boot state:
/// `esp_rom_crc32_le(UINT32_MAX, bytes)`.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn double_word(bytes: &[u8], at: usize) -> u64 {
    u64::from(word(bytes, at)) | (u64::from(word(bytes, at + 4)) << 32)
}

/// An entry of the `ota` data partition.
#[derive(Clone, Copy)]
struct Entry {
    sequence: u32,
    state: u32,
}

impl Entry {
    /// `None` for an erased entry or a wrong CRC-32.
    fn decode(bytes: &[u8; ENTRY_LENGTH]) -> Option<Self> {
        let sequence = word(bytes, 0);
        (sequence != u32::MAX && word(bytes, 28) == crc32(&bytes[..4])).then_some(Self {
            sequence,
            state: word(bytes, 24),
        })
    }

    fn encode(&self) -> [u8; ENTRY_LENGTH] {
        let mut bytes = [0xFF; ENTRY_LENGTH];
        bytes[..4].copy_from_slice(&self.sequence.to_le_bytes());
        bytes[24..28].copy_from_slice(&self.state.to_le_bytes());
        bytes[28..].copy_from_slice(&crc32(&self.sequence.to_le_bytes()).to_le_bytes());
        bytes
    }

    fn bootable(&self) -> bool {
        self.state != INVALID && self.state != ABORTED
    }

    /// OTA number of the slot that the entry selects.
    fn slot(&self) -> u32 {
        self.sequence.wrapping_sub(1) % 2
    }
}

/// The two entries of the `ota` data partition.
struct BootState([Option<Entry>; 2]);

impl BootState {
    /// The sector and the entry that the bootloader starts.
    fn selected(&self) -> Option<(usize, Entry)> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| entry.filter(Entry::bootable).map(|entry| (index, entry)))
            .max_by_key(|(_, entry)| entry.sequence)
    }

    /// An entry that selects `slot` over every other entry, and the sector
    /// to write it to: the sector that does not hold the selected entry.
    fn next(&self, slot: u32, state: u32) -> Result<(usize, Entry), Error> {
        let highest = self.0.iter().flatten().map(|entry| entry.sequence).max();
        let mut sequence = highest.unwrap_or(0).checked_add(1).ok_or(Error::Storage)?;
        if (sequence - 1) % 2 != slot {
            sequence = sequence.checked_add(1).ok_or(Error::Storage)?;
        }
        if sequence == u32::MAX {
            return Err(Error::Storage);
        }
        let sector = self.selected().map_or(0, |(index, _)| 1 - index);
        Ok((sector, Entry { sequence, state }))
    }
}

/// A floor record of the `update-floors` partition.
#[derive(Clone, Copy, Default)]
struct Record {
    sequence: u32,
    floors: Floors,
    /// The slot that `activate` selected and the versions of its update.
    candidate: Option<(u32, Floors)>,
}

impl Record {
    fn decode(bytes: &[u8; RECORD_LENGTH]) -> Option<Self> {
        if bytes[..4] != RECORD_MAGIC || word(bytes, 40) != crc32(&bytes[..40]) {
            return None;
        }
        let slot = word(bytes, 32);
        let candidate = Floors {
            security_version: word(bytes, 12),
            root_version: double_word(bytes, 24),
        };
        Some(Self {
            sequence: word(bytes, 4),
            floors: Floors {
                security_version: word(bytes, 8),
                root_version: double_word(bytes, 16),
            },
            candidate: (slot != NO_SLOT).then_some((slot, candidate)),
        })
    }

    fn encode(&self) -> [u8; RECORD_LENGTH] {
        let (slot, candidate) = self.candidate.unwrap_or((NO_SLOT, Floors::default()));
        let mut bytes = [0xFF; RECORD_LENGTH];
        bytes[..4].copy_from_slice(&RECORD_MAGIC);
        bytes[4..8].copy_from_slice(&self.sequence.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.floors.security_version.to_le_bytes());
        bytes[12..16].copy_from_slice(&candidate.security_version.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.floors.root_version.to_le_bytes());
        bytes[24..32].copy_from_slice(&candidate.root_version.to_le_bytes());
        bytes[32..36].copy_from_slice(&slot.to_le_bytes());
        let crc = crc32(&bytes[..40]);
        bytes[40..].copy_from_slice(&crc.to_le_bytes());
        bytes
    }
}

/// [`Slot`] for the ESP-IDF bootloader with application rollback.
pub struct EspIdfSlot<F> {
    flash: F,
    layout: Layout,
    damaged_floors_reported: bool,
}

impl<F: Flash> EspIdfSlot<F> {
    /// `layout.slot_number` must be 0 or 1, and both data partitions must
    /// have two sectors.
    pub fn new(flash: F, layout: Layout) -> Self {
        Self {
            flash,
            layout,
            damaged_floors_reported: false,
        }
    }

    fn running(&self) -> u32 {
        1 - self.layout.slot_number
    }

    /// Absolute address of `length` bytes at `offset` in the slot.
    fn address(&self, offset: u32, length: usize) -> Result<u32, Error> {
        u32::try_from(length)
            .ok()
            .and_then(|length| offset.checked_add(length))
            .filter(|end| *end <= self.layout.slot_length)
            .map(|_| self.layout.slot_offset + offset)
            .ok_or(Error::Geometry)
    }

    /// Erases the sector at `address` and writes `bytes` at its start.
    fn rewrite(&mut self, address: u32, bytes: &[u8]) -> Result<(), Error> {
        self.flash.erase(address, SECTOR_SIZE)?;
        self.flash.write(address, bytes)
    }

    fn boot_state(&mut self) -> Result<BootState, Error> {
        let mut entries = [None; 2];
        for (sector, entry) in entries.iter_mut().enumerate() {
            let mut bytes = [0; ENTRY_LENGTH];
            self.flash.read(
                self.layout.boot_state + sector as u32 * SECTOR_SIZE,
                &mut bytes,
            )?;
            *entry = Entry::decode(&bytes);
        }
        Ok(BootState(entries))
    }

    fn write_entry(&mut self, sector: usize, entry: Entry) -> Result<(), Error> {
        self.rewrite(
            self.layout.boot_state + sector as u32 * SECTOR_SIZE,
            &entry.encode(),
        )
    }

    /// The current record and its sector. Logs an error once when no valid
    /// record exists and at least one sector is not erased.
    fn record(&mut self) -> Result<(Option<usize>, Record), Error> {
        let mut current = (None, Record::default());
        let mut damaged = false;
        for sector in 0..2 {
            let mut bytes = [0; RECORD_LENGTH];
            self.flash
                .read(self.layout.floors + sector as u32 * SECTOR_SIZE, &mut bytes)?;
            match Record::decode(&bytes) {
                Some(record) => {
                    if current.0.is_none() || record.sequence > current.1.sequence {
                        current = (Some(sector), record);
                    }
                }
                None if bytes.iter().any(|&byte| byte != 0xFF) => damaged = true,
                None => {}
            }
        }
        if current.0.is_none() && damaged && !self.damaged_floors_reported {
            self.damaged_floors_reported = true;
            log::error!("No valid floor record in update-floors; using the build floors");
        }
        Ok(current)
    }

    /// Writes a record after the current one.
    fn write_record(
        &mut self,
        floors: Floors,
        candidate: Option<(u32, Floors)>,
    ) -> Result<(), Error> {
        let (sector, current) = self.record()?;
        let record = Record {
            sequence: current.sequence.checked_add(1).ok_or(Error::Storage)?,
            floors,
            candidate,
        };
        let sector = sector.map_or(0, |sector| 1 - sector);
        self.rewrite(
            self.layout.floors + sector as u32 * SECTOR_SIZE,
            &record.encode(),
        )
    }
}

impl<F: Flash> Slot for EspIdfSlot<F> {
    fn capacity(&self) -> u32 {
        self.layout.slot_length
    }

    fn erase(&mut self, offset: u32, length: u32) -> Result<(), Error> {
        let address = self.address(offset, length as usize)?;
        self.flash.erase(address, length)
    }

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Error> {
        let address = self.address(offset, bytes.len())?;
        self.flash.write(address, bytes)
    }

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Error> {
        let address = self.address(offset, bytes.len())?;
        self.flash.read(address, bytes)
    }

    fn floors(&mut self) -> Result<Floors, Error> {
        Ok(self.record()?.1.floors)
    }

    fn deselect(&mut self) -> Result<(), Error> {
        let (_, record) = self.record()?;
        if record
            .candidate
            .is_some_and(|(slot, _)| slot == self.layout.slot_number)
        {
            // The slot loses the update that `activate` recorded.
            self.write_record(record.floors, None)?;
        }
        let state = self.boot_state()?;
        let running = self.running();
        if state.selected().map(|(_, entry)| entry.slot()) != Some(running) {
            // The running firmware confirmed itself before the device mount.
            let (sector, entry) = state.next(running, VALID)?;
            self.write_entry(sector, entry)?;
        }
        Ok(())
    }

    fn activate(&mut self, floors: Floors) -> Result<(), Error> {
        let (_, record) = self.record()?;
        self.write_record(record.floors, Some((self.layout.slot_number, floors)))?;
        let (sector, entry) = self.boot_state()?.next(self.layout.slot_number, NEW)?;
        self.write_entry(sector, entry)
    }

    fn raise_root_floor(&mut self, version: u64) -> Result<(), Error> {
        let (_, record) = self.record()?;
        if version <= record.floors.root_version {
            return Ok(());
        }
        let floors = Floors {
            root_version: version,
            ..record.floors
        };
        self.write_record(floors, record.candidate)
    }

    fn confirm(&mut self) -> Result<(), Error> {
        // Without an entry for the running slot (a board flashed with a
        // cable), the firmware is not on trial.
        let Some((sector, entry)) = self.boot_state()?.selected() else {
            return Ok(());
        };
        if entry.slot() != self.running() {
            return Ok(());
        }
        if entry.state == NEW || entry.state == PENDING_VERIFY {
            self.write_entry(
                sector,
                Entry {
                    state: VALID,
                    ..entry
                },
            )?;
        }
        let (_, record) = self.record()?;
        if let Some((slot, versions)) = record.candidate
            && slot == self.running()
        {
            self.write_record(record.floors.max(versions), None)?;
        }
        Ok(())
    }
}
