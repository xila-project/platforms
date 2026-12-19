#![no_std]
//! Authenticated firmware update backend for boards with two firmware slots.
//!
//! The backend receives one stream through `/devices/system/firmware`:
//!
//! 1. `root.json` of the repository;
//! 2. the signature of `root.json`;
//! 3. the signed firmware manifest ([`MANIFEST_LENGTH`] bytes);
//! 4. the firmware image.
//!
//! The 8 bytes of `BEGIN` metadata hold the length of `root.json` and the
//! length of its signature, as two 32-bit little-endian integers. The backend
//! keeps the first three parts in memory. It verifies `root.json` with the root
//! key pinned in the firmware, takes the firmware keys of that root, verifies
//! the manifest and checks the board, the partition table digest, the security
//! version and the image size. Only then does it erase and write the inactive
//! slot. A rejected stream never writes flash.
//!
//! The caller supplies no trust key and no slot (Core decision 0332): the
//! stream only carries documents that the pinned root key signs.
//!
//! [`Slot`] gives the flash of the inactive slot and the boot state. The
//! Espressif firmware implements it with the update state partition of the
//! ESP-IDF bootloader.

extern crate alloc;

use alloc::vec::Vec;
use firmware_manifest::{MANIFEST_LENGTH, Manifest, Requirements};
use firmware_update::{
    AUTHENTICATED_UPDATE, Capabilities, Error, FUNCTIONAL_REVERT, FirmwareBackend,
};
use package_manager::trust::{PolicyFloor, TrustedRoot};
use verification::{ContentVerifier, MAX_SIGNATURE_BYTES, SuitePublicKey};

/// Length of the `BEGIN` metadata.
pub const METADATA_LENGTH: usize = 8;

/// Largest accepted `root.json`. `TrustedRoot::bootstrap` refuses larger
/// documents too.
pub const MAXIMUM_ROOT_LENGTH: usize = 64 * 1024;

/// Erase unit of the slot.
pub const SECTOR_SIZE: u32 = 4096;

/// Largest write that the backend accepts at once.
pub const MAXIMUM_CHUNK_SIZE: u32 = 4096;

/// Writes and reads use whole 32-bit words.
const WORD: usize = 4;

/// Bytes read at once when the backend reads the slot back.
const READ_BACK_SIZE: usize = 256;

/// The inactive firmware slot and the boot state of a board.
///
/// Offsets are relative to the start of the inactive slot. The implementation
/// must never give access to the running slot.
pub trait Slot {
    /// Size of the slot in bytes, a multiple of [`SECTOR_SIZE`].
    fn capacity(&self) -> u32;
    /// Erases `length` bytes at `offset`. Both are multiples of [`SECTOR_SIZE`].
    fn erase(&mut self, offset: u32, length: u32) -> Result<(), Error>;
    /// Writes erased flash. `offset` and the length are multiples of 4.
    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Error>;
    /// Reads flash. `offset` and the length are multiples of 4.
    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Error>;
    /// Makes the slot the next boot slot, on trial: the bootloader starts the
    /// previous slot again if the new firmware does not confirm itself.
    fn activate(&mut self) -> Result<(), Error>;
    /// Confirms the running firmware if it runs on trial. Does nothing
    /// otherwise.
    fn confirm(&mut self) -> Result<(), Error>;
}

/// What the running firmware requires from an update.
pub struct Configuration {
    /// The root key pinned in the firmware.
    pub root_key: SuitePublicKey,
    /// Board identifier of the running firmware, for example `wt32-sc01-plus`.
    pub board: &'static str,
    /// SHA-256 of the partition table in the board flash.
    pub layout_sha256: [u8; 32],
    /// Security version of the running firmware. The backend refuses a lower one.
    pub security_version: u32,
}

/// Proof that the backend wrote and read back the image of this stream.
pub struct Verified {
    generation: u32,
}

// The backend exists once and the image state lives for the whole update, so
// a box would only add a heap allocation.
#[expect(clippy::large_enum_variant)]
enum Stream {
    Idle,
    /// Receives `root.json`, its signature and the signed manifest.
    Header {
        root_length: usize,
        signature_length: usize,
        image_size: u32,
        bytes: Vec<u8>,
    },
    /// Writes the image to the slot.
    Image {
        manifest: Manifest,
        verifier: ContentVerifier,
        written: u32,
        erased: u32,
        tail: [u8; WORD],
        tail_length: usize,
    },
    /// The image is written and read back.
    Written,
}

/// The backend. Give it to `firmware_update::device::FirmwareDevice`.
pub struct Backend<S: Slot> {
    slot: S,
    configuration: Configuration,
    stream: Stream,
    generation: u32,
}

impl<S: Slot> Backend<S> {
    pub fn new(slot: S, configuration: Configuration) -> Self {
        Self {
            slot,
            configuration,
            stream: Stream::Idle,
            generation: 0,
        }
    }

    pub fn slot(&mut self) -> &mut S {
        &mut self.slot
    }

    /// Verifies the header and returns the authenticated manifest.
    fn authenticate(
        &self,
        root_length: usize,
        signature_length: usize,
        image_size: u32,
        bytes: &[u8],
    ) -> Result<Manifest, Error> {
        let (root, rest) = bytes.split_at(root_length);
        let (signature, header) = rest.split_at(signature_length);
        let trusted = TrustedRoot::bootstrap(
            root,
            signature,
            &[self.configuration.root_key],
            0,
            PolicyFloor::default(),
        )
        .map_err(|_| Error::Authentication)?;
        let keys = trusted.firmware_keys().map_err(|_| Error::Authentication)?;
        let requirements = Requirements {
            board: self.configuration.board,
            layout_sha256: self.configuration.layout_sha256,
            minimum_security_version: self.configuration.security_version,
            maximum_image_size: u64::from(self.slot.capacity()),
        };
        let manifest = keys.verify(header, &requirements).map_err(|error| {
            use firmware_manifest::Error as Refused;
            match error {
                Refused::Board | Refused::Layout => Error::Target,
                Refused::SecurityVersion => Error::SecurityVersion,
                Refused::ImageTooLarge | Refused::EmptyImage => Error::Length,
                Refused::Signature | Refused::KeyCount => Error::Authentication,
                _ => Error::Encoding,
            }
        })?;
        if manifest.image_size != u64::from(image_size) {
            return Err(Error::Length);
        }
        Ok(manifest)
    }

    /// Erases the sectors up to `end` that are not erased yet, then writes.
    fn program(&mut self, offset: u32, bytes: &[u8], erased: &mut u32) -> Result<(), Error> {
        let end = offset + bytes.len() as u32;
        while *erased < end {
            self.slot.erase(*erased, SECTOR_SIZE)?;
            *erased += SECTOR_SIZE;
        }
        self.slot.write(offset, bytes)
    }

    fn write_image(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        // A failed write leaves the stream idle: `Update` then refuses the
        // stream until an abort.
        let Stream::Image {
            manifest,
            mut verifier,
            mut written,
            mut erased,
            mut tail,
            mut tail_length,
        } = core::mem::replace(&mut self.stream, Stream::Idle)
        else {
            return Err(Error::InvalidState);
        };
        verifier.update(bytes).map_err(|_| Error::Length)?;
        let mut input = bytes;
        if tail_length > 0 {
            let count = input.len().min(WORD - tail_length);
            tail[tail_length..tail_length + count].copy_from_slice(&input[..count]);
            tail_length += count;
            input = &input[count..];
            if tail_length == WORD {
                self.program(written, &tail, &mut erased)?;
                written += WORD as u32;
                tail_length = 0;
            }
        }
        let (body, rest) = input.split_at(input.len() / WORD * WORD);
        if !body.is_empty() {
            self.program(written, body, &mut erased)?;
            written += body.len() as u32;
        }
        tail[tail_length..tail_length + rest.len()].copy_from_slice(rest);
        tail_length += rest.len();
        self.stream = Stream::Image {
            manifest,
            verifier,
            written,
            erased,
            tail,
            tail_length,
        };
        Ok(bytes.len())
    }

    /// Reads the image back from the slot and checks its SHA-256.
    fn read_back(&mut self, manifest: &Manifest) -> Result<(), Error> {
        let mut verifier = manifest
            .image_verifier()
            .map_err(|_| Error::Authentication)?;
        let mut buffer = [0u8; READ_BACK_SIZE];
        let mut offset = 0u32;
        let size = manifest.image_size as u32;
        while offset < size {
            let length = (size - offset).min(READ_BACK_SIZE as u32) as usize;
            self.slot.read(offset, &mut buffer[..length])?;
            verifier
                .update(&buffer[..length])
                .map_err(|_| Error::Authentication)?;
            offset += length as u32;
        }
        verifier.verify().map_err(|_| Error::Authentication)
    }
}

impl<S: Slot> FirmwareBackend for Backend<S> {
    type Verified = Verified;

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            max_image_size: (MAXIMUM_ROOT_LENGTH + MAX_SIGNATURE_BYTES + MANIFEST_LENGTH) as u64
                + u64::from(self.slot.capacity()),
            max_chunk_size: MAXIMUM_CHUNK_SIZE,
            guarantees: AUTHENTICATED_UPDATE | FUNCTIONAL_REVERT,
        }
    }

    fn begin(&mut self, size: u64, metadata: &[u8]) -> Result<(), Error> {
        let metadata: &[u8; METADATA_LENGTH] = metadata.try_into().map_err(|_| Error::Encoding)?;
        let [root, signature] = [0, 4].map(|start| {
            u32::from_le_bytes([
                metadata[start],
                metadata[start + 1],
                metadata[start + 2],
                metadata[start + 3],
            ]) as usize
        });
        if root == 0
            || root > MAXIMUM_ROOT_LENGTH
            || signature == 0
            || signature > MAX_SIGNATURE_BYTES
        {
            return Err(Error::Length);
        }
        let header = root + signature + MANIFEST_LENGTH;
        let image_size = size
            .checked_sub(header as u64)
            .filter(|size| {
                *size != 0
                    && *size <= u64::from(self.slot.capacity())
                    && size.is_multiple_of(WORD as u64)
            })
            .ok_or(Error::Length)? as u32;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(header)
            .map_err(|_| Error::Storage)?;
        self.generation = self.generation.wrapping_add(1);
        self.stream = Stream::Header {
            root_length: root,
            signature_length: signature,
            image_size,
            bytes,
        };
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        let Stream::Header {
            root_length,
            signature_length,
            image_size,
            bytes: header,
        } = &mut self.stream
        else {
            return self.write_image(bytes);
        };
        let total = *root_length + *signature_length + MANIFEST_LENGTH;
        let count = bytes.len().min(total - header.len());
        header.extend_from_slice(&bytes[..count]);
        if header.len() < total {
            return Ok(count);
        }
        let (root_length, signature_length, image_size) =
            (*root_length, *signature_length, *image_size);
        let header = core::mem::take(header);
        let result = self.authenticate(root_length, signature_length, image_size, &header);
        drop(header);
        let manifest = match result {
            Ok(manifest) => manifest,
            Err(error) => {
                self.stream = Stream::Idle;
                return Err(error);
            }
        };
        let verifier = manifest
            .image_verifier()
            .map_err(|_| Error::Authentication)?;
        self.stream = Stream::Image {
            manifest,
            verifier,
            written: 0,
            erased: 0,
            tail: [0; WORD],
            tail_length: 0,
        };
        Ok(count)
    }

    fn finish(&mut self) -> Result<Verified, Error> {
        let Stream::Image {
            manifest,
            verifier,
            tail_length,
            ..
        } = core::mem::replace(&mut self.stream, Stream::Idle)
        else {
            return Err(Error::InvalidState);
        };
        if tail_length != 0 {
            return Err(Error::Length);
        }
        verifier.verify().map_err(|_| Error::Authentication)?;
        self.read_back(&manifest)?;
        self.stream = Stream::Written;
        Ok(Verified {
            generation: self.generation,
        })
    }

    fn activate(&mut self, verified: Verified) -> Result<(), Error> {
        if verified.generation != self.generation || !matches!(self.stream, Stream::Written) {
            return Err(Error::InvalidState);
        }
        self.stream = Stream::Idle;
        self.generation = self.generation.wrapping_add(1);
        self.slot.activate()
    }

    fn abort(&mut self) -> Result<(), Error> {
        // The boot state does not change: an activated slot stays activated.
        self.stream = Stream::Idle;
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }

    fn confirm_running(&mut self) -> Result<(), Error> {
        self.slot.confirm()
    }
}
