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
//! the manifest and checks the board, the partition table digest, the floors
//! and the image size. A rejected header never writes flash.
//!
//! Only then does the backend write the inactive slot. Before the first erase,
//! it makes sure that the boot state does not select that slot. `ACTIVATE`
//! selects the slot only after `FINISH` verified the image. After `ACTIVATE`,
//! the backend refuses every new stream until the next start.
//!
//! The ESP-IDF bootloader tries the other slot when the selected image does
//! not load. So once a stream has erased part of the slot, a failed write, a
//! refused image or an abort before `ACTIVATE` makes the backend erase the
//! first sector of the slot (platforms#594). An abort before the first erase
//! keeps the previous firmware. An image that a power loss interrupts stays
//! until the next stream. If the erase fails, `ABORT` returns the error, and
//! the program that holds the device can send `ABORT` again. If that program
//! closes the device, each open fails until the next start. The image then
//! stays until a new stream writes the slot.
//!
//! The floors ([`Floors`]) are the lowest security version and the lowest
//! `root.json` version that an update must have. The board stores them in
//! flash. `ACTIVATE` records the versions of the authenticated update, and the
//! stored floors rise to them only after the new firmware confirms itself.
//! The floors that the firmware was built with ([`Configuration`]) apply also
//! when the stored floors are lower or lost.
//!
//! A stream that ends after the signature of `root.json` holds no update. The
//! backend then only raises the stored `root.json` floor, at `FINISH`
//! (platforms#585). So a device can refuse a revoked firmware key before the
//! next update. Such a stream never writes the slot or the boot state.
//!
//! The caller supplies no trust key and no slot (Core decision 0332): the
//! stream only carries documents that the pinned root key signs.
//!
//! [`Slot`] gives the flash of the inactive slot, the boot state and the
//! floors. [`esp_idf::EspIdfSlot`] implements it for the ESP-IDF bootloader.

extern crate alloc;

pub mod esp_idf;

use alloc::vec::Vec;
use firmware_manifest::{MANIFEST_LENGTH, Manifest, Requirements};
use firmware_update::{
    AUTHENTICATED_UPDATE, Capabilities, Error, FUNCTIONAL_REVERT, FirmwareBackend,
};
use package_manager::trust::{PolicyFloor, TrustedRoot, signature_limit};
use verification::{ContentVerifier, SuitePublicKey};

/// Length of the `BEGIN` metadata.
pub const METADATA_LENGTH: usize = 8;

/// Largest accepted `root.json`. `TrustedRoot::bootstrap` refuses larger
/// documents too (`MAX_MANIFEST_BYTES` of package_manager).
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
    /// The floors stored in flash.
    fn floors(&mut self) -> Result<Floors, Error>;
    /// Makes sure that no start runs the slot. The backend calls it before the
    /// first erase of each stream. The implementation reads the boot state
    /// from flash, not from RAM.
    fn deselect(&mut self) -> Result<(), Error>;
    /// Makes the slot the next boot slot, on trial: the bootloader starts the
    /// previous slot again if the new firmware does not confirm itself. The
    /// selection and the trial state must change in one write, so that a power
    /// loss never selects the slot without a trial. Also records `floors`, the
    /// versions of the update, for [`Slot::confirm`].
    fn activate(&mut self, floors: Floors) -> Result<(), Error>;
    /// Confirms the running firmware if it runs on trial. Then, if
    /// [`Slot::activate`] selected the running firmware, raises the stored
    /// floors to the recorded versions.
    fn confirm(&mut self) -> Result<(), Error>;
    /// Raises the stored `root.json` floor to `version`. A lower version
    /// changes nothing, and so does a power loss before the write ends.
    fn raise_root_floor(&mut self, version: u64) -> Result<(), Error>;
}

/// The lowest versions that an update must have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Floors {
    /// Lowest security version of the firmware manifest.
    pub security_version: u32,
    /// Lowest version of `root.json`.
    pub root_version: u64,
}

impl Floors {
    /// The higher of each floor.
    pub fn max(self, other: Self) -> Self {
        Self {
            security_version: self.security_version.max(other.security_version),
            root_version: self.root_version.max(other.root_version),
        }
    }
}

/// What the running firmware requires from an update.
pub struct Configuration {
    /// The root key pinned in the firmware.
    pub root_key: SuitePublicKey,
    /// Board identifier of the running firmware, for example `wt32-sc01-plus`.
    pub board: &'static str,
    /// SHA-256 of the partition table in the board flash.
    pub layout_sha256: [u8; 32],
    /// Security version of the running firmware. The backend refuses a lower
    /// one, and a lower one than the floor stored in flash.
    pub security_version: u32,
    /// Lowest `root.json` version that the firmware was built for. It applies
    /// also when the board lost the stored floors (platforms#586).
    pub root_version: u64,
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
        /// 0 for a stream that holds no update.
        image_size: u32,
        bytes: Vec<u8>,
    },
    /// An authenticated `root.json` without an update.
    Root {
        version: u64,
    },
    /// Writes the image to the slot.
    Image {
        manifest: Manifest,
        floors: Floors,
        verifier: ContentVerifier,
        written: u32,
        erased: u32,
        tail: [u8; WORD],
        tail_length: usize,
    },
    /// The image is written and read back.
    Written {
        floors: Floors,
    },
}

/// The backend. Give it to `firmware_update::device::FirmwareDevice`.
pub struct Backend<S: Slot> {
    slot: S,
    configuration: Configuration,
    stream: Stream,
    generation: u32,
    /// `ACTIVATE` ran: the next start runs the new firmware, so the backend
    /// refuses every new stream.
    activated: bool,
    /// The slot holds bytes of a stream that `ACTIVATE` did not select.
    unfinished: bool,
}

impl<S: Slot> Backend<S> {
    pub fn new(slot: S, configuration: Configuration) -> Self {
        Self {
            slot,
            configuration,
            stream: Stream::Idle,
            generation: 0,
            activated: false,
            unfinished: false,
        }
    }

    pub fn slot(&mut self) -> &mut S {
        &mut self.slot
    }

    /// The stored floors, raised to what the running firmware requires.
    fn floors(&mut self) -> Result<Floors, Error> {
        Ok(self.slot.floors()?.max(Floors {
            security_version: self.configuration.security_version,
            root_version: self.configuration.root_version,
        }))
    }

    /// Verifies `root.json` with the pinned key.
    fn trust(
        &self,
        root: &[u8],
        signature: &[u8],
        minimum_version: u64,
    ) -> Result<TrustedRoot, Error> {
        // Only a root that the pinned key signs gives firmware keys: the root
        // of another repository never does.
        TrustedRoot::bootstrap(
            root,
            signature,
            &[self.configuration.root_key],
            minimum_version,
            PolicyFloor::default(),
        )
        .map_err(|error| match error {
            package_manager::trust::Error::Rollback => Error::SecurityVersion,
            _ => Error::Authentication,
        })
    }

    /// Verifies a `root.json` without an update and returns its version.
    fn authenticate_root(&mut self, root: &[u8], signature: &[u8]) -> Result<u64, Error> {
        let floors = self.floors()?;
        let trusted = self.trust(root, signature, floors.root_version)?;
        // A root without a firmware key would raise the floor and then refuse
        // every update.
        trusted.firmware_keys().map_err(|_| Error::Authentication)?;
        Ok(trusted.version())
    }

    /// Verifies the header and returns the authenticated manifest and its
    /// versions.
    fn authenticate(
        &mut self,
        root_length: usize,
        signature_length: usize,
        image_size: u32,
        bytes: &[u8],
    ) -> Result<(Manifest, Floors), Error> {
        let floors = self.floors()?;
        let (root, rest) = bytes.split_at(root_length);
        let (signature, header) = rest.split_at(signature_length);
        let trusted = self.trust(root, signature, floors.root_version)?;
        let keys = trusted.firmware_keys().map_err(|_| Error::Authentication)?;
        let requirements = Requirements {
            board: self.configuration.board,
            layout_sha256: self.configuration.layout_sha256,
            minimum_security_version: floors.security_version,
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
        let versions = Floors {
            security_version: manifest.security_version,
            root_version: trusted.version(),
        };
        Ok((manifest, versions))
    }

    /// Erases the sectors up to `end` that are not erased yet, then writes.
    fn program(&mut self, offset: u32, bytes: &[u8], erased: &mut u32) -> Result<(), Error> {
        let end = offset + bytes.len() as u32;
        while *erased < end {
            // Set before the erase: a failed erase can leave a partial sector.
            self.unfinished = true;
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
            floors,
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
            floors,
            verifier,
            written,
            erased,
            tail,
            tail_length,
        };
        Ok(bytes.len())
    }

    /// Erases the first sector of an image that will not be activated.
    fn discard(&mut self) -> Result<(), Error> {
        if self.unfinished && !self.activated {
            self.slot.erase(0, SECTOR_SIZE)?;
            self.unfinished = false;
        }
        Ok(())
    }

    fn verify_image(&mut self) -> Result<Verified, Error> {
        let Stream::Image {
            manifest,
            floors,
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
        self.stream = Stream::Written { floors };
        Ok(Verified {
            generation: self.generation,
        })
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
            max_image_size: (MAXIMUM_ROOT_LENGTH
                + signature_limit([self.configuration.root_key])
                + MANIFEST_LENGTH) as u64
                + u64::from(self.slot.capacity()),
            max_chunk_size: MAXIMUM_CHUNK_SIZE,
            guarantees: AUTHENTICATED_UPDATE | FUNCTIONAL_REVERT,
        }
    }

    fn begin(&mut self, size: u64, metadata: &[u8]) -> Result<(), Error> {
        if self.activated {
            return Err(Error::InvalidState);
        }
        self.discard()?;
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
            // Bounds the buffer reserved before authentication (platforms#595).
            || signature > signature_limit([self.configuration.root_key])
        {
            return Err(Error::Length);
        }
        // A stream that ends here holds no update.
        let (header, image_size) = if size == (root + signature) as u64 {
            (root + signature, 0)
        } else {
            let header = root + signature + MANIFEST_LENGTH;
            let image_size = size
                .checked_sub(header as u64)
                .filter(|size| {
                    *size != 0
                        && *size <= u64::from(self.slot.capacity())
                        && size.is_multiple_of(WORD as u64)
                })
                .ok_or(Error::Length)? as u32;
            (header, image_size)
        };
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
            return self.write_image(bytes).inspect_err(|_| _ = self.discard());
        };
        let mut total = *root_length + *signature_length;
        if *image_size != 0 {
            total += MANIFEST_LENGTH;
        }
        let count = bytes.len().min(total - header.len());
        header.extend_from_slice(&bytes[..count]);
        if header.len() < total {
            return Ok(count);
        }
        let (root_length, signature_length, image_size) =
            (*root_length, *signature_length, *image_size);
        let header = core::mem::take(header);
        self.stream = Stream::Idle;
        if image_size == 0 {
            let (root, signature) = header.split_at(root_length);
            let version = self.authenticate_root(root, signature)?;
            self.stream = Stream::Root { version };
            return Ok(count);
        }
        let (manifest, floors) =
            self.authenticate(root_length, signature_length, image_size, &header)?;
        drop(header);
        let verifier = manifest
            .image_verifier()
            .map_err(|_| Error::Authentication)?;
        self.slot.deselect()?;
        self.stream = Stream::Image {
            manifest,
            floors,
            verifier,
            written: 0,
            erased: 0,
            tail: [0; WORD],
            tail_length: 0,
        };
        Ok(count)
    }

    fn finish(&mut self) -> Result<Verified, Error> {
        if let Stream::Root { version } = self.stream {
            self.stream = Stream::Idle;
            self.slot.raise_root_floor(version)?;
            // `activate` refuses this proof: no image is written.
            return Ok(Verified {
                generation: self.generation,
            });
        }
        self.verify_image().inspect_err(|_| _ = self.discard())
    }

    fn activate(&mut self, verified: Verified) -> Result<(), Error> {
        let Stream::Written { floors } = self.stream else {
            return Err(Error::InvalidState);
        };
        if verified.generation != self.generation {
            return Err(Error::InvalidState);
        }
        self.stream = Stream::Idle;
        self.generation = self.generation.wrapping_add(1);
        // Set before the write: after a failed write the boot state is not
        // known, so no new stream may erase the slot.
        self.activated = true;
        self.unfinished = false;
        self.slot.activate(floors)
    }

    fn abort(&mut self) -> Result<(), Error> {
        // The boot state does not change: an activated slot stays activated,
        // and `begin` refuses new streams. An image that is not activated
        // loses its first sector.
        self.stream = Stream::Idle;
        self.generation = self.generation.wrapping_add(1);
        self.discard()
    }

    fn confirm_running(&mut self) -> Result<(), Error> {
        self.slot.confirm()
    }
}
