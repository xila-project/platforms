//! Rules of the ESP32-S3 I2S transmitter that do not touch the hardware: the
//! bit clock divider and the state of the DMA ring. The host tests include
//! this file.

/// Descriptors in the transmit ring. The DMA reads each descriptor while
/// it sends the one before, so the CPU must give a descriptor back to the
/// DMA at most `DESCRIPTORS - 2` descriptor periods after the DMA sent it.
/// Eight descriptors leave three quarters of the ring for that.
pub(super) const DESCRIPTORS: usize = 8;

/// Full descriptors that the ring holds before the DMA starts: half the
/// ring, so that the writer has time to fill the next descriptors.
pub(super) const START_DESCRIPTORS: usize = DESCRIPTORS / 2;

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

/// The least common multiple of the supported frame sizes in memory: 1, 2,
/// 3, 4, 6 and 8 bytes. 3 and 6 bytes are 24-bit samples in 32-bit slots.
pub(super) const FRAME_ALIGNMENT: usize = 24;

/// The largest descriptor that is a multiple of `FRAME_ALIGNMENT` and fits
/// the 12-bit size field of a DMA descriptor (at most 4,095 bytes).
const MAXIMUM_DESCRIPTOR_BYTES: usize = 4080;

/// The smallest ring: 96 bytes in each descriptor. The driver checks the
/// ring once per descriptor period, so smaller descriptors make it wake too
/// often. 96 bytes are 0.5 ms of 48 kHz 16-bit stereo.
const MINIMUM_BUFFER_BYTES: usize = DESCRIPTORS * 96;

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

/// True when the ring can have `buffer_bytes` bytes.
///
/// After an underrun, the DMA starts again at a descriptor boundary, and the
/// transmitter takes that byte as the first byte of a frame. So each
/// descriptor must hold whole frames of every supported size: `buffer_bytes`
/// is a multiple of `DESCRIPTORS * FRAME_ALIGNMENT` (192), from 768 to
/// 32,640.
pub(super) fn is_valid_buffer_size(buffer_bytes: usize) -> bool {
    (MINIMUM_BUFFER_BYTES..=DESCRIPTORS * MAXIMUM_DESCRIPTOR_BYTES).contains(&buffer_bytes)
        && buffer_bytes.is_multiple_of(DESCRIPTORS * FRAME_ALIGNMENT)
}

/// The full descriptors that wait for the DMA, before the write position
/// of the CPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Queue {
    /// The oldest descriptor: the DMA starts there.
    pub(super) first: usize,
    pub(super) descriptors: usize,
}

/// Finds the full descriptors that the DMA did not send yet.
///
/// The CPU gives each descriptor to the DMA when it is full, and the DMA
/// gives it back when it has sent it. So the descriptors before the write
/// position that the DMA owns wait for the DMA, in ring order.
///
/// `dma_owned[index]` tells whether the DMA owns descriptor `index`.
/// `position` is the write position of the CPU in the ring, below
/// `DESCRIPTORS * descriptor_bytes`.
pub(super) fn queue(
    dma_owned: [bool; DESCRIPTORS],
    position: usize,
    descriptor_bytes: usize,
) -> Queue {
    let current = position / descriptor_bytes;
    // A partly filled descriptor belongs to the CPU, so it ends the search.
    let limit = DESCRIPTORS - usize::from(!position.is_multiple_of(descriptor_bytes));
    let mut descriptors = 0;
    while descriptors < limit && dma_owned[(current + DESCRIPTORS - 1 - descriptors) % DESCRIPTORS]
    {
        descriptors += 1;
    }
    Queue {
        first: (current + DESCRIPTORS - descriptors) % DESCRIPTORS,
        descriptors,
    }
}

/// True when the DMA can start: the ring holds `START_DESCRIPTORS` full
/// descriptors, or `resume` is set and it holds one. `resume` is set after
/// the DMA stopped before descriptors that the CPU had filled: they belong
/// to the stream that was playing, so they need no new start delay.
pub(super) const fn can_start(queue: Queue, resume: bool) -> bool {
    queue.descriptors >= START_DESCRIPTORS || (resume && queue.descriptors > 0)
}

/// The bytes that the CPU can write from `position`: the rest of the
/// current descriptor and the free descriptors after it.
pub(super) fn free_bytes(
    dma_owned: [bool; DESCRIPTORS],
    position: usize,
    descriptor_bytes: usize,
) -> usize {
    let current = position / descriptor_bytes;
    let free = (0..DESCRIPTORS)
        .take_while(|step| !dma_owned[(current + step) % DESCRIPTORS])
        .count();
    (free * descriptor_bytes).saturating_sub(position % descriptor_bytes)
}

/// The descriptors of the ring, as the write logic sees them. The driver
/// implements it over DMA memory (`ring.rs`), the host tests over a model.
pub(super) trait Descriptors {
    /// True when the DMA owns descriptor `index`.
    fn owned_by_dma(&self, index: usize) -> bool;

    /// The samples of descriptor `index` from `offset` to its end.
    ///
    /// # Safety
    ///
    /// The CPU must own the descriptor, so that the DMA does not read it.
    unsafe fn region(&mut self, index: usize, offset: usize) -> &mut [u8];

    /// Gives the full descriptor `index` to the DMA.
    fn give_to_dma(&mut self, index: usize);

    fn dma_owned(&self) -> [bool; DESCRIPTORS] {
        core::array::from_fn(|index| self.owned_by_dma(index))
    }
}

/// Copies samples from `fill` into the free descriptors from `position` in
/// ring order, gives each full descriptor to the DMA, advances `position`
/// and returns the bytes copied.
pub(super) fn write(
    ring: &mut impl Descriptors,
    position: &mut usize,
    descriptor_bytes: usize,
    fill: &mut dyn FnMut(&mut [u8]) -> usize,
) -> usize {
    let mut total = 0;
    loop {
        let index = *position / descriptor_bytes;
        if ring.owned_by_dma(index) {
            break;
        }
        // SAFETY: the CPU owns the descriptor, checked above.
        let region = unsafe { ring.region(index, *position % descriptor_bytes) };
        let offered = region.len();
        let written = fill(region).min(offered);
        total += written;
        *position += written;
        if written < offered {
            break;
        }
        ring.give_to_dma(index);
        *position %= DESCRIPTORS * descriptor_bytes;
    }
    total
}

/// The descriptor where the DMA starts, or `None` when `can_start` refuses.
pub(super) fn start_descriptor(
    ring: &impl Descriptors,
    position: usize,
    descriptor_bytes: usize,
    resume: bool,
) -> Option<usize> {
    let queue = queue(ring.dma_owned(), position, descriptor_bytes);
    can_start(queue, resume).then_some(queue.first)
}

/// True when the DMA stopped before full descriptors. They continue the
/// stream that was playing, so `can_start` starts them without half the ring.
pub(super) fn resumes_after_stop(
    ring: &impl Descriptors,
    position: usize,
    descriptor_bytes: usize,
) -> bool {
    queue(ring.dma_owned(), position, descriptor_bytes).descriptors > 0
}

/// The result of a write that copied `total` bytes and then tried to start
/// the DMA. Accepted samples are reported also when the start failed, so
/// that the caller does not send them twice: the next call tries the start
/// again. A write that accepted nothing reports the error.
pub(super) fn write_result<E>(total: usize, start: Result<(), E>) -> Result<usize, E> {
    match start {
        Err(error) if total == 0 => Err(error),
        _ => Ok(total),
    }
}
