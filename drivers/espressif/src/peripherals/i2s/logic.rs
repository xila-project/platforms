//! Rules of the ESP32-S3 I2S transmitter that do not touch the hardware: the
//! bit clock divider and the state of the DMA ring. The host tests include
//! this file.

/// Descriptors in the transmit ring. esp-hal needs at least four for a
/// stream buffer.
pub(super) const DESCRIPTORS: usize = 4;

/// Full descriptors that the ring holds before the DMA starts. esp-hal
/// requires the first two descriptors to be full (`DmaTxStreamBuf::push`):
/// the DMA then has one descriptor to send while the CPU links the next one.
pub(super) const START_DESCRIPTORS: usize = 2;

/// esp-hal 1.3 sets the master clock to 256 times the sample rate and
/// divides it by `256 / frame bits` with integer division.
const MASTER_CLOCK_MULTIPLE: u32 = 256;

/// The smallest bit clock divider that this driver accepts. A divider of 2
/// gives 128-bit frames, which also fill the 6-bit `TX_HALF_SAMPLE_BITS`
/// field. No test on hardware confirms that the transmitter accepts them.
const MINIMUM_BIT_CLOCK_DIVIDER: u32 = 4;

/// The most channels that a supported frame holds: 8-bit slots in a 64-bit
/// frame.
pub(super) const MAXIMUM_CHANNELS: u8 = 8;

/// Returns the divider from the master clock to the bit clock, or `None`
/// when the transmitter cannot produce the frame with the exact sample rate.
///
/// One channel uses two slots, like stereo. The bit clock is then exactly
/// `sample rate * slot_bits * slots` because the divider divides 256.
pub(super) fn bit_clock_divider(slot_bits: u8, channels: u8) -> Option<u32> {
    if !matches!(slot_bits, 8 | 16 | 32) || channels == 0 || channels > MAXIMUM_CHANNELS {
        return None;
    }
    let frame_bits = u32::from(slot_bits) * u32::from(channels.max(2));
    if !MASTER_CLOCK_MULTIPLE.is_multiple_of(frame_bits) {
        return None;
    }
    let divider = MASTER_CLOCK_MULTIPLE / frame_bits;
    (divider >= MINIMUM_BIT_CLOCK_DIVIDER).then_some(divider)
}

/// True when the ring holds enough samples to start the DMA.
pub(super) const fn can_start(filled: usize, descriptor_bytes: usize) -> bool {
    filled >= START_DESCRIPTORS * descriptor_bytes
}

/// The samples of the ring that the DMA did not send when it stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Unsent {
    /// The descriptor that holds the oldest unsent sample.
    pub(super) first: usize,
    /// The unsent bytes, from the start of `first` in ring order.
    pub(super) bytes: usize,
}

/// Finds the samples that a stopped DMA did not send.
///
/// The DMA gives each descriptor back to the CPU when it has sent it. When
/// the CPU links a descriptor after the DMA read a null `next` pointer, the
/// DMA stops before that descriptor, which stays owned by the DMA. So after
/// the stop, the descriptors before the write position that the DMA still
/// owns hold unsent samples, as do the `position % descriptor_bytes` bytes
/// of the partly filled descriptor.
///
/// `dma_owned[index]` tells whether the DMA owns descriptor `index`.
/// `position` is the write position of the CPU in the ring, below
/// `DESCRIPTORS * descriptor_bytes`.
pub(super) fn unsent(
    dma_owned: [bool; DESCRIPTORS],
    position: usize,
    descriptor_bytes: usize,
) -> Unsent {
    let current = position / descriptor_bytes;
    let partial = position % descriptor_bytes;
    // A partly filled descriptor belongs to the CPU, so it ends the search.
    let limit = DESCRIPTORS - usize::from(partial != 0);
    let mut full = 0;
    while full < limit && dma_owned[(current + DESCRIPTORS - 1 - full) % DESCRIPTORS] {
        full += 1;
    }
    Unsent {
        first: (current + DESCRIPTORS - full) % DESCRIPTORS,
        bytes: full * descriptor_bytes + partial,
    }
}

/// Moves the samples that a stopped DMA did not send to the start of
/// `samples`, in stream order, and returns their length. `samples` is the
/// whole ring, split evenly between the descriptors.
pub(super) fn recover(
    samples: &mut [u8],
    dma_owned: [bool; DESCRIPTORS],
    position: usize,
) -> usize {
    let descriptor_bytes = samples.len() / DESCRIPTORS;
    let unsent = unsent(dma_owned, position, descriptor_bytes);
    samples.rotate_left(unsent.first * descriptor_bytes);
    unsent.bytes
}
