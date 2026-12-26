//! Damaged floor records are reported once at error level for each
//! `EspIdfSlot` instance.

use core::fmt;
use firmware_update::Error;
use firmware_update_backend::{
    Floors, SECTOR_SIZE, Slot,
    esp_idf::{EspIdfSlot, Flash, Layout},
};
use log::{Level, LoggerTrait, Record};
use std::sync::Mutex;

const BOOT_STATE: u32 = 0;
const FLOORS: u32 = 2 * SECTOR_SIZE;
const SLOT_OFFSET: u32 = 4 * SECTOR_SIZE;
const SLOT_LENGTH: u32 = 2 * SECTOR_SIZE;

static MESSAGES: Mutex<Vec<(Level, String)>> = Mutex::new(Vec::new());

struct CaptureLogger;

impl LoggerTrait for CaptureLogger {
    fn enabled(&self, _: Level) -> bool {
        true
    }

    fn write(&self, _: fmt::Arguments) {}

    fn log(&self, record: &Record) {
        MESSAGES
            .lock()
            .unwrap()
            .push((record.level, format!("{}", record.arguments)));
    }
}

struct MemoryFlash(Vec<u8>);

impl MemoryFlash {
    fn new() -> Self {
        Self(vec![0xFF; (SLOT_OFFSET + SLOT_LENGTH) as usize])
    }

    fn set_word(&mut self, address: u32, value: u32) {
        let at = address as usize;
        self.0[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
}

impl Flash for &mut MemoryFlash {
    fn erase(&mut self, address: u32, length: u32) -> Result<(), Error> {
        self.0[address as usize..(address + length) as usize].fill(0xFF);
        Ok(())
    }

    fn write(&mut self, address: u32, bytes: &[u8]) -> Result<(), Error> {
        let start = address as usize;
        for (target, byte) in self.0[start..start + bytes.len()].iter_mut().zip(bytes) {
            *target &= byte;
        }
        Ok(())
    }

    fn read(&mut self, address: u32, bytes: &mut [u8]) -> Result<(), Error> {
        bytes.copy_from_slice(&self.0[address as usize..address as usize + bytes.len()]);
        Ok(())
    }
}

fn slot(flash: &mut MemoryFlash) -> EspIdfSlot<&mut MemoryFlash> {
    EspIdfSlot::new(
        flash,
        Layout {
            slot_offset: SLOT_OFFSET,
            slot_length: SLOT_LENGTH,
            slot_number: 1,
            boot_state: BOOT_STATE,
            floors: FLOORS,
        },
    )
}

#[test]
fn damaged_floors_are_logged_once() {
    log::initialize(&CaptureLogger).unwrap();

    // Erased sectors look like a fresh partition and log nothing.
    let mut flash = MemoryFlash::new();
    assert_eq!(slot(&mut flash).floors().unwrap(), Floors::default());
    assert!(MESSAGES.lock().unwrap().is_empty());

    // One valid record and one damaged sector keep the valid record silently.
    slot(&mut flash).raise_root_floor(3).unwrap();
    flash.set_word(FLOORS + SECTOR_SIZE, 0);
    assert_eq!(
        slot(&mut flash).floors().unwrap(),
        Floors {
            security_version: 0,
            root_version: 3,
        }
    );
    assert!(MESSAGES.lock().unwrap().is_empty());

    // Both sectors damaged: one error log per instance even on repeated reads.
    flash.set_word(FLOORS, 0);
    let mut damaged = slot(&mut flash);
    assert_eq!(damaged.floors().unwrap(), Floors::default());
    assert_eq!(damaged.floors().unwrap(), Floors::default());
    {
        let messages = MESSAGES.lock().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].0, Level::Error);
        assert!(
            messages[0].1.contains("No valid floor record"),
            "{}",
            messages[0].1
        );
    }

    // One erased sector and one damaged sector also log once on a new instance.
    MESSAGES.lock().unwrap().clear();
    let mut half_damaged = MemoryFlash::new();
    half_damaged.set_word(FLOORS, 0);
    let mut instance = slot(&mut half_damaged);
    assert_eq!(instance.floors().unwrap(), Floors::default());
    assert_eq!(instance.floors().unwrap(), Floors::default());
    let messages = MESSAGES.lock().unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].0, Level::Error);
}
