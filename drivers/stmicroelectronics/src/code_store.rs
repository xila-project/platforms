//! Backend of the Core code store on a NOR flash that the processor also maps.

use core::{ptr, slice};

use code_store::{Backend, Error, Result};
use embedded_storage::nor_flash::NorFlash;

/// The journal of the store: two blocks at the start of the region.
const JOURNAL_SIZE: u32 = 2 * BLOCK_SIZE;
const BLOCK_SIZE: u32 = 4096;
/// The store programs whole units of this size. It is the largest one that the
/// store accepts, and gives the longest seal for its journal.
const PROGRAM_SIZE: u32 = 16;

/// The region of the code store.
pub struct Region<F> {
    flash: F,
    address: usize,
}

impl<F: NorFlash> Region<F> {
    /// # Safety
    ///
    /// The processor must see the bytes of `flash` from `address`, to read and to
    /// run them, for the rest of the program. Each completed change must be visible
    /// there. During an operation on the flash, nothing may use these addresses.
    /// After an operation that fails, an access may cause a fault, but it must not give
    /// wrong bytes.
    pub unsafe fn new(flash: F, address: usize) -> Self {
        const { assert!((BLOCK_SIZE as usize).is_multiple_of(F::ERASE_SIZE)) };
        const { assert!((PROGRAM_SIZE as usize).is_multiple_of(F::WRITE_SIZE)) };
        Self { flash, address }
    }

    /// Address of the region for the processor.
    pub fn address(&self) -> usize {
        self.address
    }

    /// Length of the region in bytes.
    pub fn length(&self) -> u32 {
        self.flash.capacity() as u32
    }

    /// Erases the journal: the region holds no image after this.
    pub fn format(&mut self) -> Result<()> {
        self.flash
            .erase(0, JOURNAL_SIZE)
            .map_err(|_| Error::Storage)
    }
}

impl<F: NorFlash> Backend for Region<F> {
    fn erase_size(&self) -> u32 {
        F::ERASE_SIZE as u32
    }

    fn program_size(&self) -> u32 {
        PROGRAM_SIZE
    }

    fn erase(&mut self, offset: u32) -> Result<()> {
        self.flash
            .erase(offset, offset + F::ERASE_SIZE as u32)
            .map_err(|_| Error::Storage)
    }

    fn program(&mut self, offset: u32, bytes: &[u8]) -> Result<()> {
        self.flash.write(offset, bytes).map_err(|_| Error::Storage)
    }

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<()> {
        self.flash.read(offset, bytes).map_err(|_| Error::Storage)
    }

    fn mapped(&self, offset: u32, length: u32) -> Result<&[u8]> {
        let address = self.execution_address(offset)?;
        if length > self.length() - offset {
            return Err(Error::Geometry);
        }
        // SAFETY: the range is inside the region, which `new` requires to be
        // readable. The borrow of `self` excludes a change of the region.
        Ok(
            unsafe {
                slice::from_raw_parts(ptr::with_exposed_provenance(address), length as usize)
            },
        )
    }

    fn execution_address(&self, offset: u32) -> Result<usize> {
        if offset > self.length() {
            return Err(Error::Geometry);
        }
        Ok(self.address + offset as usize)
    }
}

#[cfg(all(test, not(target_os = "none")))]
mod tests {
    use super::*;
    use crate::partition::{self, Partition, split};
    use code_store::{Check, Digest, Layout, Store};
    use embedded_storage::nor_flash::{ErrorType, NorFlashErrorKind, ReadNorFlash};
    use std::{boxed::Box, vec};

    const SIZE: u32 = 8 * BLOCK_SIZE;
    const BOUNDARY: u32 = 4 * BLOCK_SIZE;
    const IMAGE: &[u8] = b"an immutable image";
    /// SHA-256 of `IMAGE`.
    const DIGEST: [u8; 32] = [
        0xa8, 0x0e, 0xbf, 0x58, 0x19, 0x22, 0x6b, 0xb6, 0xec, 0xed, 0xf2, 0xa4, 0x60, 0xc8, 0xd1,
        0xc1, 0xe4, 0xb0, 0x14, 0xb7, 0xdd, 0x3d, 0xe2, 0x72, 0x45, 0x24, 0x3a, 0x53, 0x5c, 0xb3,
        0x3f, 0xfa,
    ];

    /// NOR flash in memory: an erase sets the bits, and a write only clears bits.
    struct Flash(*mut u8);

    impl Flash {
        /// A flash that another program filled with zeroes.
        fn used() -> Self {
            Self(Box::leak(vec![0; SIZE as usize].into_boxed_slice()).as_mut_ptr())
        }

        fn bytes(&mut self, offset: u32, length: usize) -> &mut [u8] {
            assert!(offset as usize + length <= SIZE as usize);
            // SAFETY: the range is inside the leaked bytes, and one thread uses them.
            unsafe { slice::from_raw_parts_mut(self.0.add(offset as usize), length) }
        }
    }

    impl ErrorType for Flash {
        type Error = NorFlashErrorKind;
    }

    impl ReadNorFlash for Flash {
        const READ_SIZE: usize = 1;

        fn read(
            &mut self,
            offset: u32,
            bytes: &mut [u8],
        ) -> core::result::Result<(), NorFlashErrorKind> {
            bytes.copy_from_slice(self.bytes(offset, bytes.len()));
            Ok(())
        }

        fn capacity(&self) -> usize {
            SIZE as usize
        }
    }

    impl NorFlash for Flash {
        const WRITE_SIZE: usize = 1;
        const ERASE_SIZE: usize = BLOCK_SIZE as usize;

        fn erase(&mut self, from: u32, to: u32) -> core::result::Result<(), NorFlashErrorKind> {
            assert!(from.is_multiple_of(BLOCK_SIZE) && to.is_multiple_of(BLOCK_SIZE));
            self.bytes(from, (to - from) as usize).fill(0xff);
            Ok(())
        }

        fn write(
            &mut self,
            offset: u32,
            bytes: &[u8],
        ) -> core::result::Result<(), NorFlashErrorKind> {
            for (stored, new) in self.bytes(offset, bytes.len()).iter_mut().zip(bytes) {
                *stored &= new;
            }
            Ok(())
        }
    }

    /// The part of the file system, the region of the store and its address.
    fn board() -> (Partition<Flash>, Region<Partition<Flash>>, usize) {
        let flash = Flash::used();
        // SAFETY: the boundary is inside the leaked bytes.
        let address = unsafe { flash.0.add(BOUNDARY as usize) }.expose_provenance();
        let (files, code) = split(flash, BOUNDARY);
        // SAFETY: the bytes stay at this address, and one thread uses them.
        (files, unsafe { Region::new(code, address) }, address)
    }

    fn open<F: NorFlash>(region: &mut Region<F>) -> Result<Store<'_>> {
        let end = region.length();
        let layout = Layout {
            identifier: 1,
            start: 0,
            end,
        };
        Store::open(region, layout)
    }

    #[test]
    fn a_partition_does_not_reach_the_other_one() {
        let (mut files, mut region, _) = board();
        let outside = Err(partition::Error::OutOfBounds);
        assert_eq!(files.erase(0, BOUNDARY + BLOCK_SIZE), outside);
        assert_eq!(files.write(BOUNDARY - 1, &[0; 2]), outside);
        assert_eq!(files.read(BOUNDARY, &mut [0]), outside);
        assert_eq!(files.erase(BLOCK_SIZE, 0), outside);
        let length = region.length();
        assert_eq!(length, SIZE - BOUNDARY);
        assert_eq!(region.erase(length), Err(Error::Storage));
        assert!(region.mapped(length - 1, 2).is_err());
        assert!(region.execution_address(length + 1).is_err());
        assert!(region.mapped(length - 1, 1).is_ok());

        // An erase of all files keeps the region, and the opposite.
        region.erase(0).unwrap();
        region.program(0, &[0x5a; 16]).unwrap();
        files.erase(0, BOUNDARY).unwrap();
        assert_eq!(region.mapped(0, 16), Ok([0x5a; 16].as_slice()));
        region.erase(0).unwrap();
        files.write(BOUNDARY - 2, b"ok").unwrap();
        region.erase(0).unwrap();
        let mut end = [0; 2];
        files.read(BOUNDARY - 2, &mut end).unwrap();
        assert_eq!(&end, b"ok");
    }

    #[test]
    fn a_formatted_region_keeps_an_image_after_a_restart() {
        let (_, mut region, address) = board();
        assert!(matches!(open(&mut region), Err(Error::Corrupt)));
        region.format().unwrap();
        let digest = Digest::decode(1, &DIGEST).unwrap();
        {
            let store = open(&mut region).unwrap();
            let mut writer = store.reserve(IMAGE.len() as u32).unwrap();
            writer.write(IMAGE).unwrap();
            assert_eq!(writer.verify(digest).unwrap().activate(), Ok(1));
        }
        let store = open(&mut region).unwrap();
        let expected = address + JOURNAL_SIZE as usize;
        store
            .inspect(1, digest, |bytes, execution| {
                assert_eq!(bytes, IMAGE);
                assert_eq!((bytes.as_ptr().addr(), execution), (expected, expected));
            })
            .unwrap();
        assert!(store.acquire(1, digest, Check::FirstUse).is_ok());
    }
}
