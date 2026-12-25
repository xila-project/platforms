//! The ESP-IDF boot state and the floor record in a flash in RAM, with power
//! loss after a given number of flash operations and a model of the
//! bootloader.

mod support;

use firmware_update::{Error, Update};
use firmware_update_backend::{
    Backend, Configuration, Floors, SECTOR_SIZE, Slot,
    esp_idf::{EspIdfSlot, Flash, Layout},
};
use support::{key, public, signed_root, update_file};

const BOOT_STATE: u32 = 0;
const FLOORS: u32 = 2 * SECTOR_SIZE;
const SLOTS: [u32; 2] = [4 * SECTOR_SIZE, 8 * SECTOR_SIZE];
const SLOT_LENGTH: u32 = 4 * SECTOR_SIZE;

const VERSIONS: Floors = Floors {
    security_version: 7,
    root_version: 3,
};

/// NOR flash in RAM: a write only clears bits. After `budget` erase or write
/// operations, the power fails: the next operation does nothing, or writes
/// only the first half of its bytes when `torn` is set, and fails.
struct MemoryFlash {
    bytes: Vec<u8>,
    budget: Option<usize>,
    torn: bool,
}

impl MemoryFlash {
    fn new() -> Self {
        Self {
            bytes: vec![0xFF; (SLOTS[1] + SLOT_LENGTH) as usize],
            budget: None,
            torn: false,
        }
    }

    /// `false` when the power fails before this operation.
    fn spend(&mut self) -> bool {
        match &mut self.budget {
            Some(0) => false,
            Some(budget) => {
                *budget -= 1;
                true
            }
            None => true,
        }
    }

    fn word(&self, address: u32) -> u32 {
        let at = address as usize;
        u32::from_le_bytes(self.bytes[at..at + 4].try_into().unwrap())
    }

    fn set_word(&mut self, address: u32, value: u32) {
        let at = address as usize;
        self.bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn entry(&self, sector: u32) -> &[u8] {
        let at = (BOOT_STATE + sector * SECTOR_SIZE) as usize;
        &self.bytes[at..at + 32]
    }
}

impl Flash for &mut MemoryFlash {
    fn erase(&mut self, address: u32, length: u32) -> Result<(), Error> {
        assert!(address.is_multiple_of(SECTOR_SIZE) && length.is_multiple_of(SECTOR_SIZE));
        if !self.spend() {
            return Err(Error::Storage);
        }
        self.bytes[address as usize..(address + length) as usize].fill(0xFF);
        Ok(())
    }

    fn write(&mut self, address: u32, bytes: &[u8]) -> Result<(), Error> {
        assert!(address.is_multiple_of(4) && bytes.len().is_multiple_of(4));
        let powered = self.spend();
        let count = match (powered, self.torn) {
            (true, _) => bytes.len(),
            (false, true) => bytes.len() / 2,
            (false, false) => 0,
        };
        let start = address as usize;
        for (target, byte) in self.bytes[start..start + count].iter_mut().zip(bytes) {
            *target &= byte;
        }
        if powered { Ok(()) } else { Err(Error::Storage) }
    }

    fn read(&mut self, address: u32, bytes: &mut [u8]) -> Result<(), Error> {
        bytes.copy_from_slice(&self.bytes[address as usize..address as usize + bytes.len()]);
        Ok(())
    }
}

/// The slot that does not run when `ota_<running>` runs.
fn slot(flash: &mut MemoryFlash, running: u32) -> EspIdfSlot<&mut MemoryFlash> {
    let slot_number = 1 - running;
    EspIdfSlot::new(
        flash,
        Layout {
            slot_offset: SLOTS[slot_number as usize],
            slot_length: SLOT_LENGTH,
            slot_number,
            boot_state: BOOT_STATE,
            floors: FLOORS,
        },
    )
}

/// CRC-32 of a sequence number, as in the ESP-IDF boot state.
fn crc(sequence: u32) -> u32 {
    let mut crc = 0u32;
    for byte in sequence.to_le_bytes() {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Starts the flash as the ESP-IDF bootloader with application rollback
/// does, and returns the OTA number of the slot that runs.
fn boot(flash: &mut MemoryFlash) -> u32 {
    loop {
        let selected = (0..2)
            .map(|sector| BOOT_STATE + sector * SECTOR_SIZE)
            .filter(|&address| {
                let sequence = flash.word(address);
                let state = flash.word(address + 24);
                sequence != u32::MAX
                    && flash.word(address + 28) == crc(sequence)
                    && state != 3
                    && state != 4
            })
            .max_by_key(|&address| flash.word(address));
        let Some(address) = selected else {
            return 0;
        };
        let slot = (flash.word(address) - 1) % 2;
        match flash.word(address + 24) {
            // New: start on trial.
            0 => {
                flash.set_word(address + 24, 1);
                return slot;
            }
            // Pending verify: the trial failed.
            1 => flash.set_word(address + 24, 4),
            _ => return slot,
        }
    }
}

fn state(flash: &mut MemoryFlash, running: u32) -> Floors {
    slot(flash, running).floors().unwrap()
}

/// A board that `ota_0` runs, with a verified image in `ota_1`, activated.
fn activated() -> MemoryFlash {
    let mut flash = MemoryFlash::new();
    let mut ota_1 = slot(&mut flash, 0);
    ota_1.deselect().unwrap();
    ota_1.activate(VERSIONS).unwrap();
    flash
}

#[test]
fn writes_the_entries_of_esp_idf() {
    let mut flash = MemoryFlash::new();
    slot(&mut flash, 0).deselect().unwrap();
    // Sequence 1, Valid, from the tests of esp-bootloader-esp-idf 0.7.0.
    let mut expected = [0xFF; 32];
    expected[..4].copy_from_slice(&[1, 0, 0, 0]);
    expected[24..].copy_from_slice(&[2, 0, 0, 0, 154, 152, 67, 71]);
    assert_eq!(flash.entry(0), expected);
    slot(&mut flash, 0).activate(VERSIONS).unwrap();
    // Sequence 2, New.
    expected[..4].copy_from_slice(&[2, 0, 0, 0]);
    expected[24..].copy_from_slice(&[0, 0, 0, 0, 116, 55, 246, 85]);
    assert_eq!(flash.entry(1), expected);
}

#[test]
fn raises_the_floors_after_the_confirmation() {
    let mut flash = activated();
    assert_eq!(state(&mut flash, 0), Floors::default());
    assert_eq!(boot(&mut flash), 1);
    assert_eq!(state(&mut flash, 1), Floors::default());
    slot(&mut flash, 1).confirm().unwrap();
    assert_eq!(state(&mut flash, 1), VERSIONS);
    assert_eq!(boot(&mut flash), 1);
    assert_eq!(boot(&mut flash), 1);
}

#[test]
fn a_rollback_raises_nothing() {
    let mut flash = activated();
    assert_eq!(boot(&mut flash), 1);
    // The new firmware stops before its confirmation.
    assert_eq!(boot(&mut flash), 0);
    slot(&mut flash, 0).confirm().unwrap();
    assert_eq!(state(&mut flash, 0), Floors::default());
    // The next stream removes the recorded versions.
    slot(&mut flash, 0).deselect().unwrap();
    slot(&mut flash, 0).confirm().unwrap();
    assert_eq!(state(&mut flash, 0), Floors::default());
    assert_eq!(boot(&mut flash), 0);
}

#[test]
fn deselects_an_activated_slot() {
    let mut flash = activated();
    slot(&mut flash, 0).deselect().unwrap();
    assert_eq!(boot(&mut flash), 0);
    assert_eq!(boot(&mut flash), 0);
}

#[test]
fn a_power_loss_during_activate_never_starts_the_slot_without_a_trial() {
    // `activate` erases and writes the floor record, then the entry.
    for budget in 0..4 {
        for torn in [false, true] {
            let mut flash = MemoryFlash::new();
            slot(&mut flash, 0).deselect().unwrap();
            flash.budget = Some(budget);
            flash.torn = torn;
            assert_eq!(
                slot(&mut flash, 0).activate(VERSIONS),
                Err(Error::Storage),
                "{budget} {torn}"
            );
            flash.budget = None;
            assert_eq!(boot(&mut flash), 0, "{budget} {torn}");
            slot(&mut flash, 0).confirm().unwrap();
            assert_eq!(state(&mut flash, 0), Floors::default(), "{budget} {torn}");
        }
    }
}

#[test]
fn a_power_loss_during_the_confirmation_starts_a_working_firmware() {
    // `confirm` erases and writes the entry, then the floor record.
    for budget in 0..4 {
        for torn in [false, true] {
            let mut flash = activated();
            assert_eq!(boot(&mut flash), 1);
            flash.budget = Some(budget);
            flash.torn = torn;
            assert_eq!(
                slot(&mut flash, 1).confirm(),
                Err(Error::Storage),
                "{budget} {torn}"
            );
            flash.budget = None;
            if budget < 2 {
                // The entry of the new firmware is lost: the previous one starts.
                assert_eq!(boot(&mut flash), 0, "{budget} {torn}");
                slot(&mut flash, 0).confirm().unwrap();
                assert_eq!(state(&mut flash, 0), Floors::default(), "{budget} {torn}");
            } else {
                // The new firmware is valid: the next start raises the floors.
                assert_eq!(boot(&mut flash), 1, "{budget} {torn}");
                slot(&mut flash, 1).confirm().unwrap();
                assert_eq!(state(&mut flash, 1), VERSIONS, "{budget} {torn}");
            }
        }
    }
}

#[test]
fn a_power_loss_keeps_the_previous_floors() {
    let mut flash = activated();
    boot(&mut flash);
    slot(&mut flash, 1).confirm().unwrap();
    for torn in [false, true] {
        flash.budget = Some(1);
        flash.torn = torn;
        let mut ota_0 = slot(&mut flash, 1);
        assert_eq!(ota_0.deselect(), Ok(()));
        assert_eq!(
            ota_0.activate(Floors {
                security_version: 9,
                root_version: 9,
            }),
            Err(Error::Storage)
        );
        flash.budget = None;
        assert_eq!(state(&mut flash, 1), VERSIONS);
    }
}

#[test]
fn a_damaged_entry_does_not_stop_the_confirmation() {
    let mut flash = activated();
    assert_eq!(boot(&mut flash), 1);
    // The entry of `ota_0`, in the first sector, loses its CRC-32.
    flash.set_word(BOOT_STATE + 28, 0);
    slot(&mut flash, 1).confirm().unwrap();
    assert_eq!(state(&mut flash, 1), VERSIONS);
    assert_eq!(boot(&mut flash), 1);
}

#[test]
fn keeps_the_slot_access_inside_the_slot() {
    let mut flash = MemoryFlash::new();
    let mut ota_1 = slot(&mut flash, 0);
    assert_eq!(ota_1.write(SLOT_LENGTH - 4, &[0; 8]), Err(Error::Geometry));
    assert_eq!(ota_1.erase(SLOT_LENGTH, SECTOR_SIZE), Err(Error::Geometry));
    ota_1.erase(0, SECTOR_SIZE).unwrap();
    ota_1.write(0, &[1, 2, 3, 4]).unwrap();
    assert_eq!(flash.word(SLOTS[1]), 0x0403_0201);
    assert_eq!(flash.word(SLOTS[0]), u32::MAX);
}

/// Sends `root.json`, its signature and the update file in chunks of at most
/// 1000 bytes.
fn send(
    update: &mut Update<Backend<EspIdfSlot<&mut MemoryFlash>>>,
    file: &[u8],
) -> Result<(), Error> {
    let (root, signature) = signed_root(&key(1), &key(3), 3);
    let mut metadata = [0; 8];
    metadata[..4].copy_from_slice(&(root.len() as u32).to_le_bytes());
    metadata[4..].copy_from_slice(&(signature.len() as u32).to_le_bytes());
    let bytes = [&root[..], &signature, file].concat();
    update.begin(bytes.len() as u64, &metadata)?;
    let mut offset = 0;
    while offset < bytes.len() {
        offset += update.write(&bytes[offset..bytes.len().min(offset + 1000)])?;
    }
    update.finish()
}

fn backend(
    flash: &mut MemoryFlash,
    root_version: u64,
) -> Update<Backend<EspIdfSlot<&mut MemoryFlash>>> {
    Update::new(Backend::new(
        slot(flash, 0),
        Configuration {
            root_key: public(&key(1)),
            board: "test-board",
            layout_sha256: [7; 32],
            security_version: 0,
            root_version,
        },
    ))
}

/// The second stream of the review of platforms#575: after `ACTIVATE`, a
/// program sends the signed header of the same update with other image
/// bytes, from a backend that has no record of the activation.
#[test]
fn a_refused_second_stream_never_starts() {
    let file = update_file(&key(3), "test-board", [7; 32], 5, &[0x47; 8192]);
    let mut flash = MemoryFlash::new();
    let mut update = backend(&mut flash, 0);
    send(&mut update, &file).unwrap();
    update.activate().unwrap();
    drop(update);
    let mut other = file.clone();
    *other.last_mut().unwrap() = 0;
    let mut update = backend(&mut flash, 0);
    assert_eq!(send(&mut update, &other), Err(Error::Authentication));
    drop(update);
    assert_eq!(boot(&mut flash), 0);
    assert_eq!(boot(&mut flash), 0);
    slot(&mut flash, 0).confirm().unwrap();
    assert_eq!(state(&mut flash, 0), Floors::default());
}

/// A flash tool or a defect damaged both floor records, so the board reads no
/// stored floor.
#[test]
fn the_build_root_floor_applies_when_both_records_are_damaged() {
    let file = update_file(&key(3), "test-board", [7; 32], 5, &[0x47; 8192]);
    let mut flash = MemoryFlash::new();
    for sector in 0..2 {
        flash.set_word(FLOORS + sector * SECTOR_SIZE, 0);
    }
    assert_eq!(state(&mut flash, 0), Floors::default());
    // `send` uses `root.json` version 3.
    let mut update = backend(&mut flash, 4);
    assert_eq!(send(&mut update, &file), Err(Error::SecurityVersion));
}

#[test]
fn a_power_loss_while_the_root_floor_rises_keeps_the_previous_floors() {
    // The call erases the sector of the older record, then writes it.
    for budget in 0..2 {
        for torn in [false, true] {
            let mut flash = activated();
            boot(&mut flash);
            slot(&mut flash, 1).confirm().unwrap();
            flash.budget = Some(budget);
            flash.torn = torn;
            assert_eq!(
                slot(&mut flash, 1).raise_root_floor(9),
                Err(Error::Storage),
                "{budget} {torn}"
            );
            flash.budget = None;
            assert_eq!(state(&mut flash, 1), VERSIONS, "{budget} {torn}");
            slot(&mut flash, 1).raise_root_floor(9).unwrap();
            assert_eq!(
                state(&mut flash, 1),
                Floors {
                    root_version: 9,
                    ..VERSIONS
                },
                "{budget} {torn}"
            );
        }
    }
}

#[test]
fn a_raised_root_floor_keeps_the_recorded_update() {
    let mut flash = activated();
    slot(&mut flash, 0).raise_root_floor(2).unwrap();
    assert_eq!(boot(&mut flash), 1);
    slot(&mut flash, 1).confirm().unwrap();
    assert_eq!(state(&mut flash, 1), VERSIONS);
}
