//! Streams through `firmware_update::Update` with keys generated in the test.

use ed25519_dalek::{Signer, SigningKey};
use firmware_manifest::{Manifest, Version};
use firmware_update::{Error, State, Update};
use firmware_update_backend::{Backend, Configuration, SECTOR_SIZE, Slot};
use package_manifest::{
    NamedKey, ROOT_DOMAIN, ROOT_SCHEMA_URL, Root, SuitePolicy, TRUST_FORMAT_VERSION,
    encode_public_key, encode_root,
};
use verification::{Sha256Verifier, SuitePublicKey};

const BOARD: &str = "test-board";
const LAYOUT: [u8; 32] = [7; 32];
const CAPACITY: u32 = 4 * SECTOR_SIZE;

/// A slot in RAM that checks the flash rules: write only erased bytes, erase
/// whole sectors, and keep word alignment.
struct MemorySlot {
    bytes: Vec<u8>,
    erases: usize,
    writes: usize,
    activated: bool,
    confirmed: bool,
}

impl MemorySlot {
    fn new() -> Self {
        Self {
            bytes: vec![0x5A; CAPACITY as usize],
            erases: 0,
            writes: 0,
            activated: false,
            confirmed: false,
        }
    }
}

impl Slot for &mut MemorySlot {
    fn capacity(&self) -> u32 {
        CAPACITY
    }

    fn erase(&mut self, offset: u32, length: u32) -> Result<(), Error> {
        assert!(offset.is_multiple_of(SECTOR_SIZE) && length.is_multiple_of(SECTOR_SIZE));
        self.bytes[offset as usize..(offset + length) as usize].fill(0xFF);
        self.erases += 1;
        Ok(())
    }

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Error> {
        assert!(offset.is_multiple_of(4) && bytes.len().is_multiple_of(4));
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

    fn activate(&mut self) -> Result<(), Error> {
        self.activated = true;
        Ok(())
    }

    fn confirm(&mut self) -> Result<(), Error> {
        self.confirmed = true;
        Ok(())
    }
}

fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn public(key: &SigningKey) -> SuitePublicKey {
    SuitePublicKey::from_ed25519(&key.verifying_key().to_bytes())
}

fn named(id: &str, key: &SigningKey) -> NamedKey {
    NamedKey {
        id: id.into(),
        public_key: encode_public_key(&public(key)),
    }
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut digest = Sha256Verifier::new();
    digest.update(bytes).unwrap();
    digest.finalize().unwrap()
}

/// `root.json` and its signature.
type SignedRoot = (Vec<u8>, Vec<u8>);

/// `root.json` with one firmware key, and its signature by `root`.
fn signed_root(root: &SigningKey, firmware: &SigningKey) -> SignedRoot {
    let document = encode_root(&Root {
        schema: Some(ROOT_SCHEMA_URL.into()),
        format_version: TRUST_FORMAT_VERSION,
        version: 1,
        root_keys: vec![named("root", root)],
        root_policy: SuitePolicy::Ed25519,
        repository_keys: vec![named("repository", &key(2))],
        repository_policy: SuitePolicy::Ed25519,
        package_policy: SuitePolicy::Ed25519,
        firmware_keys: vec![named("firmware", firmware)],
    })
    .unwrap()
    .into_bytes();
    let message = package_manifest::signed_message(ROOT_DOMAIN, &public(root), &document).unwrap();
    let signature = [&[1][..], &root.sign(&message).to_bytes()].concat();
    (document, signature)
}

/// The signed manifest followed by the image.
fn update_file(firmware: &SigningKey, board: &str, layout: [u8; 32], image: &[u8]) -> Vec<u8> {
    let body = Manifest::new(
        board,
        layout,
        1,
        Version {
            major: 0,
            minor: 1,
            patch: 0,
        },
        image.len() as u64,
        sha256(image),
    )
    .unwrap()
    .encode();
    let signature = firmware
        .sign(&firmware_manifest::signed_message(&body))
        .to_bytes();
    [&body[..], &signature, image].concat()
}

struct Stream {
    metadata: [u8; 8],
    bytes: Vec<u8>,
}

fn stream(root: &(Vec<u8>, Vec<u8>), update: &[u8]) -> Stream {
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

fn configuration() -> Configuration {
    Configuration {
        root_key: public(&key(1)),
        board: BOARD,
        layout_sha256: LAYOUT,
        security_version: 1,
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
    let stream = stream(
        &signed_root(&key(1), &key(3)),
        &update_file(&key(3), BOARD, LAYOUT, &image),
    );
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    send(&mut update, &stream).unwrap();
    update.activate().unwrap();
    assert_eq!(update.state(), State::PendingBoot);
    drop(update);
    assert_eq!(&slot.bytes[..image.len()], &image[..]);
    assert!(slot.activated);
    assert_eq!(slot.erases, 3);
}

/// Each case must fail before the first erase or write of the slot.
#[test]
fn refuses_a_bad_header_without_touching_flash() {
    let image = image();
    let valid_root = signed_root(&key(1), &key(3));
    let cases: [(&str, SignedRoot, Vec<u8>, Error); 4] = [
        (
            "root signed by another key",
            signed_root(&key(9), &key(3)),
            update_file(&key(3), BOARD, LAYOUT, &image),
            Error::Authentication,
        ),
        (
            "manifest signed by a key that is not in root.json",
            valid_root.clone(),
            update_file(&key(4), BOARD, LAYOUT, &image),
            Error::Authentication,
        ),
        (
            "other board",
            valid_root.clone(),
            update_file(&key(3), "other-board", LAYOUT, &image),
            Error::Target,
        ),
        (
            "other partition table",
            valid_root.clone(),
            update_file(&key(3), BOARD, [8; 32], &image),
            Error::Target,
        ),
    ];
    for (name, root, update_file, expected) in cases {
        let mut slot = MemorySlot::new();
        let mut update = Update::new(Backend::new(&mut slot, configuration()));
        assert_eq!(
            send(&mut update, &stream(&root, &update_file)),
            Err(expected),
            "{name}"
        );
        assert_eq!(update.activate(), Err(Error::InvalidState), "{name}");
        drop(update);
        assert_eq!(
            (slot.erases, slot.writes, slot.activated),
            (0, 0, false),
            "{name}"
        );
    }
}

#[test]
fn refuses_a_changed_image_and_never_activates_it() {
    let mut slot = MemorySlot::new();
    let image = image();
    let mut file = update_file(&key(3), BOARD, LAYOUT, &image);
    let last = file.len() - 1;
    file[last] ^= 1;
    let stream = stream(&signed_root(&key(1), &key(3)), &file);
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    assert_eq!(send(&mut update, &stream), Err(Error::Authentication));
    assert_eq!(update.activate(), Err(Error::InvalidState));
    drop(update);
    assert!(!slot.activated);
}

#[test]
fn refuses_a_lower_security_version() {
    let mut slot = MemorySlot::new();
    let image = image();
    let stream = stream(
        &signed_root(&key(1), &key(3)),
        &update_file(&key(3), BOARD, LAYOUT, &image),
    );
    let mut configuration = configuration();
    configuration.security_version = 2;
    let mut update = Update::new(Backend::new(&mut slot, configuration));
    assert_eq!(send(&mut update, &stream), Err(Error::SecurityVersion));
}

#[test]
fn refuses_an_image_larger_than_the_slot() {
    let mut slot = MemorySlot::new();
    let image = vec![0; CAPACITY as usize + 4];
    let stream = stream(
        &signed_root(&key(1), &key(3)),
        &update_file(&key(3), BOARD, LAYOUT, &image),
    );
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    assert_eq!(
        update.begin(stream.bytes.len() as u64, &stream.metadata),
        Err(Error::Length)
    );
}

#[test]
fn an_abort_makes_the_verified_image_stale() {
    let mut slot = MemorySlot::new();
    let image = image();
    let stream = stream(
        &signed_root(&key(1), &key(3)),
        &update_file(&key(3), BOARD, LAYOUT, &image),
    );
    let mut update = Update::new(Backend::new(&mut slot, configuration()));
    send(&mut update, &stream).unwrap();
    update.abort().unwrap();
    assert_eq!(update.activate(), Err(Error::InvalidState));
    update.confirm_running().unwrap();
    drop(update);
    assert!(!slot.activated);
    assert!(slot.confirmed);
}
