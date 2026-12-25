//! Streams through `firmware_update::Update` with keys generated in the test.

mod support;

use firmware_update::{Error, FirmwareBackend, State, Update};
use firmware_update_backend::{Backend, Configuration, Floors, SECTOR_SIZE, Slot};
use support::{SignedRoot, key, public, signed_root, signed_root_with, update_file};

const BOARD: &str = "test-board";
const LAYOUT: [u8; 32] = [7; 32];
const CAPACITY: u32 = 4 * SECTOR_SIZE;

/// A slot in RAM that checks the flash rules: write only erased bytes, erase
/// whole sectors, and keep word alignment. It also refuses to change the slot
/// while the boot state selects it.
struct MemorySlot {
    bytes: Vec<u8>,
    erases: usize,
    writes: usize,
    deselects: usize,
    /// The boot state selects this slot for the next start.
    selected: bool,
    confirmed: bool,
    floors: Floors,
    /// The versions that `activate` recorded.
    recorded: Option<Floors>,
    /// Every erase fails.
    fail_erase: bool,
    /// Writes at or after this offset fail.
    fail_writes_from: u32,
}

impl MemorySlot {
    fn new() -> Self {
        Self {
            bytes: vec![0x5A; CAPACITY as usize],
            erases: 0,
            writes: 0,
            deselects: 0,
            selected: false,
            confirmed: false,
            floors: Floors::default(),
            recorded: None,
            fail_erase: false,
            fail_writes_from: CAPACITY,
        }
    }

    fn untouched(&self) -> bool {
        self.erases == 0 && self.writes == 0 && self.deselects == 0 && !self.selected
    }
}

impl Slot for &mut MemorySlot {
    fn capacity(&self) -> u32 {
        CAPACITY
    }

    fn erase(&mut self, offset: u32, length: u32) -> Result<(), Error> {
        assert!(!self.selected, "erase of the selected slot");
        assert!(offset.is_multiple_of(SECTOR_SIZE) && length.is_multiple_of(SECTOR_SIZE));
        if self.fail_erase {
            return Err(Error::Storage);
        }
        self.bytes[offset as usize..(offset + length) as usize].fill(0xFF);
        self.erases += 1;
        Ok(())
    }

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Error> {
        assert!(!self.selected, "write to the selected slot");
        assert!(offset.is_multiple_of(4) && bytes.len().is_multiple_of(4));
        if offset >= self.fail_writes_from {
            return Err(Error::Storage);
        }
        let target = &mut self.bytes[offset as usize..offset as usize + bytes.len()];
        assert!(
            target.iter().all(|byte| *byte == 0xFF),
            "write to flash that is not erased"
        );
        target.copy_from_slice(bytes);
        self.writes += 1;
        Ok(())
    }

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Error> {
        bytes.copy_from_slice(&self.bytes[offset as usize..offset as usize + bytes.len()]);
        Ok(())
    }

    fn floors(&mut self) -> Result<Floors, Error> {
        Ok(self.floors)
    }

    fn deselect(&mut self) -> Result<(), Error> {
        self.deselects += 1;
        self.selected = false;
        Ok(())
    }

    fn activate(&mut self, floors: Floors) -> Result<(), Error> {
        self.selected = true;
        self.recorded = Some(floors);
        Ok(())
    }

    fn raise_root_floor(&mut self, version: u64) -> Result<(), Error> {
        self.floors.root_version = self.floors.root_version.max(version);
        Ok(())
    }

    fn confirm(&mut self) -> Result<(), Error> {
        self.confirmed = true;
        Ok(())
    }
}

struct Stream {
    metadata: [u8; 8],
    bytes: Vec<u8>,
}

fn stream(root: &SignedRoot, update: &[u8]) -> Stream {
    let mut metadata = [0; 8];
    metadata[..4].copy_from_slice(&(root.0.len() as u32).to_le_bytes());
    metadata[4..].copy_from_slice(&(root.1.len() as u32).to_le_bytes());
    Stream {
        metadata,
        bytes: [&root.0[..], &root.1, update].concat(),
    }
}

fn image() -> Vec<u8> {
    (0..2 * SECTOR_SIZE + 100)
        .map(|index| (index * 7) as u8)
        .collect()
}

/// `root.json` version 3 signed by the pinned key, with firmware key 3.
fn official_root() -> SignedRoot {
    signed_root(&key(1), &key(3), 3)
}

/// A valid update of security version 5.
fn valid_stream(image: &[u8]) -> Stream {
    stream(
        &official_root(),
        &update_file(&key(3), BOARD, LAYOUT, 5, image),
    )
}

fn configuration() -> Configuration {
    Configuration {
        root_key: public(&key(1)),
        board: BOARD,
        layout_sha256: LAYOUT,
        security_version: 1,
        root_version: 0,
    }
}

/// Sends the stream in chunks of uneven sizes and returns the first error.
fn send(update: &mut Update<Backend<&mut MemorySlot>>, stream: &Stream) -> Result<(), Error> {
    update.begin(stream.bytes.len() as u64, &stream.metadata)?;
    let mut offset = 0;
    let mut size = 1;
    while offset < stream.bytes.len() {
        let end = (offset + size).min(stream.bytes.len());
        offset += update.write(&stream.bytes[offset..end])?;
        size = size * 3 % 5000 + 1;
    }
    update.finish()
}

#[test]
fn writes_reads_back_and_activates_a_valid_image() {
    let mut slot = MemorySlot::new();
    let image = image();
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    send(&mut update, &valid_stream(&image)).unwrap();
    update.activate().unwrap();
    assert_eq!(update.state(), State::PendingBoot);
    drop(update);
    assert_eq!(&slot.bytes[..image.len()], &image[..]);
    assert!(slot.selected);
    assert_eq!(slot.deselects, 1);
    assert_eq!(slot.erases, 3);
    assert_eq!(
        slot.recorded,
        Some(Floors {
            security_version: 5,
            root_version: 3,
        })
    );
}

/// Each case must fail before the slot or the boot state changes.
#[test]
fn refuses_a_bad_header_without_touching_flash() {
    let image = image();
    let stored = Floors {
        security_version: 4,
        root_version: 2,
    };
    let cases: [(&str, SignedRoot, Vec<u8>, Error); 7] = [
        (
            "valid root of another repository that lists a firmware key",
            signed_root(&key(9), &key(3), 3),
            update_file(&key(3), BOARD, LAYOUT, 5, &image),
            Error::Authentication,
        ),
        (
            "manifest signed by a key that is not in root.json",
            official_root(),
            update_file(&key(4), BOARD, LAYOUT, 5, &image),
            Error::Authentication,
        ),
        (
            "other board",
            official_root(),
            update_file(&key(3), "other-board", LAYOUT, 5, &image),
            Error::Target,
        ),
        (
            "other partition table",
            official_root(),
            update_file(&key(3), BOARD, [8; 32], 5, &image),
            Error::Target,
        ),
        (
            "security version under the build floor",
            official_root(),
            update_file(&key(3), BOARD, LAYOUT, 0, &image),
            Error::SecurityVersion,
        ),
        (
            "security version under the stored floor",
            official_root(),
            update_file(&key(3), BOARD, LAYOUT, 3, &image),
            Error::SecurityVersion,
        ),
        (
            "root.json older than the stored floor",
            signed_root(&key(1), &key(3), 1),
            update_file(&key(3), BOARD, LAYOUT, 5, &image),
            Error::SecurityVersion,
        ),
    ];
    for (name, root, update_file, expected) in cases {
        let mut slot = MemorySlot::new();
        slot.floors = stored;
        let mut update = Update::new(Backend::new(&mut slot, configuration()));
        assert_eq!(
            send(&mut update, &stream(&root, &update_file)),
            Err(expected),
            "{name}"
        );
        assert_eq!(update.activate(), Err(Error::InvalidState), "{name}");
        drop(update);
        assert!(slot.untouched(), "{name}");
    }
}

#[test]
fn refuses_a_changed_image_and_never_activates_it() {
    let mut slot = MemorySlot::new();
    let mut stream = valid_stream(&image());
    let last = stream.bytes.len() - 1;
    stream.bytes[last] ^= 1;
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    assert_eq!(send(&mut update, &stream), Err(Error::Authentication));
    assert_eq!(update.activate(), Err(Error::InvalidState));
    drop(update);
    assert!(!slot.selected);
    assert_eq!(slot.recorded, None);
    assert!(first_sector_erased(&slot));
}

fn first_sector_erased(slot: &MemorySlot) -> bool {
    slot.bytes[..SECTOR_SIZE as usize]
        .iter()
        .all(|byte| *byte == 0xFF)
}

#[test]
fn refuses_a_signature_longer_than_the_root_key_signature() {
    let mut slot = MemorySlot::new();
    let mut stream = valid_stream(&image());
    // An Ed25519 signature has 65 bytes with its suite byte.
    stream.metadata[4..].copy_from_slice(&66u32.to_le_bytes());
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    assert_eq!(
        update.begin(stream.bytes.len() as u64, &stream.metadata),
        Err(Error::Length)
    );
    drop(update);
    assert!(slot.untouched());
}

#[test]
fn refuses_an_image_larger_than_the_slot() {
    let mut slot = MemorySlot::new();
    let stream = valid_stream(&vec![0; CAPACITY as usize + 4]);
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    assert_eq!(
        update.begin(stream.bytes.len() as u64, &stream.metadata),
        Err(Error::Length)
    );
    drop(update);
    assert!(slot.untouched());
}

#[test]
fn an_abort_makes_the_verified_image_stale() {
    let mut slot = MemorySlot::new();
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    send(&mut update, &valid_stream(&image())).unwrap();
    update.abort().unwrap();
    assert_eq!(update.activate(), Err(Error::InvalidState));
    update.confirm_running().unwrap();
    drop(update);
    assert!(!slot.selected);
    assert!(slot.confirmed);
    assert!(first_sector_erased(&slot));
}

/// The signed header of a valid update followed by other image bytes.
fn second_stream() -> Stream {
    let image = image();
    let mut stream = valid_stream(&image);
    let start = stream.bytes.len() - image.len();
    stream.bytes[start + 100] ^= 0xFF;
    stream
}

/// A program installs and activates an update, closes the device, then sends
/// the signed header of the same update with other image bytes.
#[test]
fn refuses_a_second_stream_after_activate() {
    let mut slot = MemorySlot::new();
    let image = image();
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    send(&mut update, &valid_stream(&image)).unwrap();
    update.activate().unwrap();
    // Closing the device aborts the transaction.
    update.abort().unwrap();
    assert_eq!(
        send(&mut update, &second_stream()),
        Err(Error::InvalidState)
    );
    drop(update);
    assert!(slot.selected);
    assert_eq!(&slot.bytes[..image.len()], &image[..]);
}

#[test]
fn deselects_the_slot_before_a_new_stream_writes_it() {
    let mut slot = MemorySlot::new();
    // The boot state selects the slot, but the backend has no record of the
    // activation: only the flash tells.
    slot.selected = true;
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    assert_eq!(
        send(&mut update, &second_stream()),
        Err(Error::Authentication)
    );
    assert_eq!(update.activate(), Err(Error::InvalidState));
    drop(update);
    assert!(!slot.selected);
    assert_eq!(slot.deselects, 1);
}

/// The header and the first `image_bytes` bytes of the image of `stream`.
fn partial(stream: &Stream, image_bytes: usize) -> &[u8] {
    &stream.bytes[..stream.bytes.len() - image().len() + image_bytes]
}

#[test]
fn a_failed_write_erases_the_first_sector() {
    let mut slot = MemorySlot::new();
    slot.fail_writes_from = SECTOR_SIZE;
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    assert_eq!(
        send(&mut update, &valid_stream(&image())),
        Err(Error::Storage)
    );
    drop(update);
    assert!(!slot.selected);
    assert!(first_sector_erased(&slot));
}

#[test]
fn an_abort_erases_the_first_sector_only_after_the_first_erase() {
    let stream = valid_stream(&image());
    for (image_bytes, erased) in [(0, false), (SECTOR_SIZE as usize + 8, true)] {
        let mut slot = MemorySlot::new();
        let mut update = Update::new(Backend::new(&mut slot, configuration()));
        update
            .begin(stream.bytes.len() as u64, &stream.metadata)
            .unwrap();
        let bytes = partial(&stream, image_bytes);
        let mut offset = 0;
        while offset < bytes.len() {
            offset += update.write(&bytes[offset..]).unwrap();
        }
        update.abort().unwrap();
        drop(update);
        assert_eq!(first_sector_erased(&slot), erased);
        // Before the first erase, the previous firmware stays intact.
        assert_eq!(slot.erases == 0, !erased);
    }
}

#[test]
fn an_erase_error_is_reported_and_retried() {
    let mut slot = MemorySlot::new();
    let stream = valid_stream(&image());
    let mut backend = Backend::new(&mut slot, configuration());
    backend
        .begin(stream.bytes.len() as u64, &stream.metadata)
        .unwrap();
    let bytes = partial(&stream, SECTOR_SIZE as usize + 8);
    let mut offset = 0;
    while offset < bytes.len() {
        offset += backend.write(&bytes[offset..]).unwrap();
    }
    backend.slot().fail_erase = true;
    assert_eq!(backend.abort(), Err(Error::Storage));
    assert_eq!(
        backend.begin(stream.bytes.len() as u64, &stream.metadata),
        Err(Error::Storage)
    );
    assert!(!first_sector_erased(backend.slot()));
    backend.slot().fail_erase = false;
    backend
        .begin(stream.bytes.len() as u64, &stream.metadata)
        .unwrap();
    assert!(first_sector_erased(backend.slot()));
}

#[test]
fn a_refused_image_keeps_its_error_when_the_erase_fails() {
    let mut slot = MemorySlot::new();
    let mut stream = valid_stream(&image());
    let last = stream.bytes.len() - 1;
    stream.bytes[last] ^= 1;
    let mut backend = Backend::new(&mut slot, configuration());
    backend
        .begin(stream.bytes.len() as u64, &stream.metadata)
        .unwrap();
    let mut offset = 0;
    while offset < stream.bytes.len() {
        offset += backend.write(&stream.bytes[offset..]).unwrap();
    }
    backend.slot().fail_erase = true;
    assert_eq!(backend.finish().err(), Some(Error::Authentication));
    assert!(!first_sector_erased(backend.slot()));
    backend.slot().fail_erase = false;
    backend.abort().unwrap();
    assert!(first_sector_erased(backend.slot()));
}

/// `root.json` and its signature without an update file.
fn root_stream(root: &SignedRoot) -> Stream {
    stream(root, &[])
}

#[test]
fn a_root_only_stream_raises_the_root_floor_and_nothing_else() {
    let mut slot = MemorySlot::new();
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    send(&mut update, &root_stream(&official_root())).unwrap();
    assert_eq!(update.activate(), Err(Error::InvalidState));
    drop(update);
    assert_eq!(
        slot.floors,
        Floors {
            security_version: 0,
            root_version: 3,
        }
    );
    assert!(slot.untouched());
}

#[test]
fn a_root_only_stream_of_another_or_an_older_root_changes_nothing() {
    let stored = Floors {
        security_version: 0,
        root_version: 2,
    };
    for (root, build_floor, expected) in [
        (signed_root(&key(9), &key(3), 3), 0, Error::Authentication),
        // It would raise the floor and then refuse every update.
        (
            signed_root_with(&key(1), Vec::new(), 3),
            0,
            Error::Authentication,
        ),
        (signed_root(&key(1), &key(3), 1), 0, Error::SecurityVersion),
        // The build floor is above the stored floor.
        (signed_root(&key(1), &key(3), 3), 4, Error::SecurityVersion),
    ] {
        let mut slot = MemorySlot::new();
        slot.floors = stored;
        let configuration = Configuration {
            root_version: build_floor,
            ..configuration()
        };
        let mut update = Update::new(Backend::new(&mut slot, configuration));
        assert_eq!(send(&mut update, &root_stream(&root)), Err(expected));
        drop(update);
        assert_eq!(slot.floors, stored);
        assert!(slot.untouched());
    }
}
