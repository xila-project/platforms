//! The circular DMA ring of the transmitter.
//!
//! The ring is one allocation of DMA-capable internal memory: `DESCRIPTORS`
//! descriptors, then the samples. The descriptors are linked in a circle
//! when the stream starts, and the CPU never changes a link while the DMA
//! runs. The CPU gives a full descriptor to the DMA with its owner bit, and
//! the DMA gives it back when it has sent it (automatic write-back). The DMA
//! checks the owner bit, so it stops at the first descriptor that the CPU
//! did not fill again, instead of sending old samples.
//!
//! esp-hal 1.3 has no circular transmit buffer. Its `DmaTxStreamBuf` links
//! each full descriptor at the end of the list, but the DMA reads the link
//! of a descriptor before it sends it. On the WT32-SC01 Plus, the DMA then
//! stopped after about nine descriptors with three full descriptors linked
//! (platforms#534).

use core::{
    alloc::Layout,
    ptr::{self, NonNull},
    sync::atomic::{Ordering, fence},
};

use esp_hal::dma::{DmaDescriptor, DmaTxBuffer, Owner, Preparation};
use memory::{CapabilityFlags, global_manager};
use peripherals::i2s::Error;

use super::logic::DESCRIPTORS;

pub(super) struct Ring {
    pointer: NonNull<u8>,
    layout: Layout,
    descriptor_bytes: usize,
}

// SAFETY: only the driver state, behind its mutex, accesses the ring.
unsafe impl Send for Ring {}

impl Ring {
    /// Reserves a ring of `buffer_bytes` samples, filled with silence and
    /// linked in a circle. The CPU owns every descriptor.
    pub(super) fn new(buffer_bytes: usize) -> Result<Self, Error> {
        let layout = Layout::from_size_align(
            DESCRIPTORS * size_of::<DmaDescriptor>() + buffer_bytes,
            align_of::<DmaDescriptor>().max(4),
        )
        .map_err(|_| Error::InvalidArgument)?;
        let capabilities = CapabilityFlags::DirectMemoryAccess | CapabilityFlags::AlwaysAccessible;
        // SAFETY: the layout has a nonzero size.
        let pointer = unsafe { global_manager().allocate(capabilities, layout) };
        let ring = Self {
            pointer: NonNull::new(pointer).ok_or(Error::OutOfMemory)?,
            layout,
            descriptor_bytes: buffer_bytes / DESCRIPTORS,
        };
        // SAFETY: the allocation holds the descriptors, then the samples. Both
        // are 4-byte aligned, and no DMA uses them yet.
        unsafe {
            ring.samples().write_bytes(0, buffer_bytes);
            for index in 0..DESCRIPTORS {
                let mut descriptor = DmaDescriptor::EMPTY;
                descriptor.set_size(ring.descriptor_bytes);
                descriptor.set_length(ring.descriptor_bytes);
                descriptor.set_suc_eof(true);
                descriptor.set_owner(Owner::Cpu);
                descriptor.buffer = ring.samples().add(index * ring.descriptor_bytes);
                descriptor.next = ring.descriptor((index + 1) % DESCRIPTORS);
                ring.descriptor(index).write(descriptor);
            }
        }
        Ok(ring)
    }

    fn descriptor(&self, index: usize) -> *mut DmaDescriptor {
        debug_assert!(index <= DESCRIPTORS);
        // SAFETY: at most one past the last descriptor.
        unsafe { self.pointer.as_ptr().cast::<DmaDescriptor>().add(index) }
    }

    fn samples(&self) -> *mut u8 {
        self.descriptor(DESCRIPTORS).cast()
    }

    /// True when the DMA owns descriptor `index`. The DMA writes the owner
    /// bit, so the read is volatile.
    pub(super) fn owned_by_dma(&self, index: usize) -> bool {
        // SAFETY: the descriptor is in the allocation and initialized.
        let flags = unsafe { ptr::addr_of!((*self.descriptor(index)).flags).read_volatile() };
        DmaDescriptor {
            flags,
            ..DmaDescriptor::EMPTY
        }
        .owner()
            == Owner::Dma
    }

    pub(super) fn dma_owned(&self) -> [bool; DESCRIPTORS] {
        core::array::from_fn(|index| self.owned_by_dma(index))
    }

    /// The samples of descriptor `index` from `offset` to its end. The CPU
    /// must own the descriptor: the DMA does not read it then.
    pub(super) fn region(&mut self, index: usize, offset: usize) -> &mut [u8] {
        debug_assert!(!self.owned_by_dma(index) && offset < self.descriptor_bytes);
        // SAFETY: the region is in the samples of the descriptor, which only
        // the CPU accesses until `queue`.
        unsafe {
            core::slice::from_raw_parts_mut(
                self.samples().add(index * self.descriptor_bytes + offset),
                self.descriptor_bytes - offset,
            )
        }
    }

    /// Gives the full descriptor `index` to the DMA.
    pub(super) fn queue(&mut self, index: usize) {
        // The samples must be in memory before the DMA sees the owner bit.
        fence(Ordering::SeqCst);
        // SAFETY: the descriptor is in the allocation, and the CPU owns it, so
        // the DMA does not write it now.
        unsafe {
            let flags = ptr::addr_of_mut!((*self.descriptor(index)).flags);
            let mut descriptor = DmaDescriptor {
                flags: flags.read_volatile(),
                ..DmaDescriptor::EMPTY
            };
            descriptor.set_length(self.descriptor_bytes);
            descriptor.set_owner(Owner::Dma);
            flags.write_volatile(descriptor.flags);
        }
    }

    /// The buffer of a transfer that starts at descriptor `index`.
    pub(super) fn transfer_from(&self, index: usize) -> RingStart {
        RingStart(self.descriptor(index))
    }
}

impl Drop for Ring {
    fn drop(&mut self) {
        // SAFETY: the driver stops the transfer before it drops the ring.
        unsafe { global_manager().deallocate(self.pointer.as_ptr(), self.layout) };
    }
}

/// The esp-hal buffer of a transfer over the ring: the first descriptor.
pub(super) struct RingStart(*mut DmaDescriptor);

// SAFETY: only the driver state, behind its mutex, holds it.
unsafe impl Send for RingStart {}

// SAFETY: the driver stops every transfer before it drops the ring, so the
// descriptors and the samples stay valid during the transfer.
unsafe impl DmaTxBuffer for RingStart {
    type View = Self;
    type Final = Self;

    fn prepare(&mut self) -> Preparation {
        Preparation {
            start: self.0,
            accesses_psram: false,
            burst_align: None,
            // The DMA stops at a descriptor that the CPU did not fill again.
            check_owner: Some(true),
            auto_write_back: true,
        }
    }

    fn into_view(self) -> Self {
        self
    }

    fn from_view(view: Self) -> Self {
        view
    }
}
