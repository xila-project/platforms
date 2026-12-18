//! Host tests of the ESP32-S3 I2S transmitter rules: the bit clock divider and
//! the recovery of the DMA ring after the transmitter stopped.

#[path = "../src/peripherals/i2s/logic.rs"]
mod logic;

use logic::{
    DESCRIPTORS, FRAME_ALIGNMENT, MAXIMUM_CHANNELS, Unsent, bit_clock_divider, can_start,
    is_valid_buffer_size, recover, unsent,
};

#[test]
fn accepted_frames_give_the_exact_bit_clock() {
    let mut accepted = 0;
    for slot_bits in [8, 16, 32] {
        for channels in 1..=MAXIMUM_CHANNELS {
            let Some(divider) = bit_clock_divider(slot_bits, channels) else {
                continue;
            };
            accepted += 1;
            let slots = u32::from(channels.max(2));
            for sample_rate in [8_000, 44_100, 48_000, 96_000, 192_000] {
                // esp-hal: master clock = 256 * sample rate, bit clock =
                // master clock / divider.
                assert_eq!(
                    sample_rate * 256 / divider,
                    sample_rate * u32::from(slot_bits) * slots
                );
            }
        }
    }
    assert_eq!(accepted, 9);
}

#[test]
fn frames_are_accepted_only_with_an_exact_bit_clock() {
    for (slot_bits, channels, divider) in [
        (16, 1, Some(8)),
        (16, 2, Some(8)),
        (32, 2, Some(4)),
        (16, 4, Some(4)),
        (8, 8, Some(4)),
        // 128-bit frames: a divider of 2, not confirmed on hardware.
        (16, 8, None),
        (32, 4, None),
        // More than 256 bits: esp-hal would compute a divider of 0.
        (32, 9, None),
        // 16 channels overflow the channel mask of esp-hal.
        (8, 16, None),
        (24, 2, None),
        (16, 0, None),
    ] {
        assert_eq!(bit_clock_divider(slot_bits, channels), divider);
    }
    for slot_bits in [8, 16, 32] {
        for channels in [3, 5, 6, 7] {
            assert_eq!(bit_clock_divider(slot_bits, channels), None);
        }
    }
}

#[test]
fn no_value_overflows() {
    for slot_bits in 0..=u8::MAX {
        for channels in 0..=u8::MAX {
            if let Some(divider) = bit_clock_divider(slot_bits, channels) {
                assert!(divider >= 4 && 256_u32.is_multiple_of(divider));
                assert!(channels <= MAXIMUM_CHANNELS);
            }
        }
    }
}

#[test]
fn the_dma_starts_with_two_full_descriptors() {
    assert!(!can_start(0, 1024));
    assert!(!can_start(2047, 1024));
    assert!(can_start(2048, 1024));
}

#[test]
fn unsent_samples_follow_the_write_position() {
    let none = [false; DESCRIPTORS];
    for (dma_owned, position, first, bytes) in [
        // Every descriptor was sent: only the partly filled one is left.
        (none, 2 * 1024 + 100, 2, 100),
        // Descriptors 1 and 2 were linked after the DMA stopped.
        ([false, true, true, false], 3 * 1024 + 10, 1, 2 * 1024 + 10),
        // The whole ring is unsent, and the next descriptor to fill is 2.
        ([true; DESCRIPTORS], 2 * 1024, 2, 4 * 1024),
        (none, 0, 0, 0),
    ] {
        assert_eq!(unsent(dma_owned, position, 1024), Unsent { first, bytes });
    }
}

/// The descriptor of the WT32-SC01 Plus ring (4,032 bytes).
const DESCRIPTOR_BYTES: usize = 1008;
const RING_BYTES: usize = DESCRIPTORS * DESCRIPTOR_BYTES;

/// A model of the esp-hal 1.3 `DmaTxStreamBuf` and of the DMA. The DMA reads
/// the `next` pointer of a descriptor when it loads the descriptor.
struct Ring {
    samples: Vec<u8>,
    dma_owned: [bool; DESCRIPTORS],
    next: [Option<usize>; DESCRIPTORS],
    /// The descriptor that the DMA sends, with the `next` pointer that it read.
    loaded: Option<(usize, Option<usize>)>,
    /// The write cursor of the CPU.
    index: usize,
    offset: usize,
}

impl Ring {
    /// `I2sTx::write` with `filled` bytes pushed before the start.
    fn start(samples: Vec<u8>, filled: usize) -> Self {
        assert!((DESCRIPTOR_BYTES..=RING_BYTES).contains(&filled));
        let full = filled / DESCRIPTOR_BYTES;
        let mut ring = Self {
            samples,
            dma_owned: core::array::from_fn(|index| index < full),
            next: core::array::from_fn(|index| (index + 1 < full).then_some(index + 1)),
            loaded: None,
            index: full % DESCRIPTORS,
            offset: filled % DESCRIPTOR_BYTES,
        };
        ring.loaded = Some((0, ring.next[0]));
        ring
    }

    /// `DmaTxStreamBufView::available_bytes`.
    fn available(&self) -> usize {
        (0..DESCRIPTORS)
            .map(|step| (self.index + step) % DESCRIPTORS)
            .take_while(|&index| !self.dma_owned[index])
            .count()
            * DESCRIPTOR_BYTES
            - self.offset
    }

    /// `DmaTxStreamBufView::push_with`: copies into one contiguous region and
    /// links each descriptor that it fills at the end of the list.
    fn push(&mut self, data: &[u8]) -> usize {
        let start = self.index * DESCRIPTOR_BYTES + self.offset;
        let end = (start + self.available()).min(RING_BYTES);
        let count = data.len().min(end - start);
        self.samples[start..start + count].copy_from_slice(&data[..count]);
        let mut remaining = count;
        while remaining >= DESCRIPTOR_BYTES - self.offset {
            remaining -= DESCRIPTOR_BYTES - self.offset;
            self.offset = 0;
            let index = self.index;
            self.dma_owned[index] = true;
            self.next[index] = None;
            self.next[(index + DESCRIPTORS - 1) % DESCRIPTORS] = Some(index);
            self.index = (index + 1) % DESCRIPTORS;
        }
        self.offset += remaining;
        count
    }

    /// The DMA sends the loaded descriptor, gives it back to the CPU and
    /// loads the next one, if it read a link.
    fn send_descriptor(&mut self, sent: &mut Vec<u8>) {
        let (index, next) = self.loaded.expect("the DMA is stopped");
        let start = index * DESCRIPTOR_BYTES;
        sent.extend_from_slice(&self.samples[start..start + DESCRIPTOR_BYTES]);
        self.dma_owned[index] = false;
        self.loaded = next.map(|next| (next, self.next[next]));
    }

    /// The driver after the transmitter stopped: the unsent samples at the
    /// start of the buffer, and their length.
    fn recover(mut self, position: usize) -> (Vec<u8>, usize) {
        assert!(self.loaded.is_none());
        let unsent = recover(&mut self.samples, self.dma_owned, position);
        (self.samples, unsent)
    }
}

fn stream(length: usize) -> Vec<u8> {
    (0..length).map(|index| (index % 251) as u8).collect()
}

#[test]
fn descriptors_linked_after_the_dma_stopped_are_sent_after_the_restart() {
    // 48 kHz 16-bit stereo, writes of one descriptor (finding of platforms#534).
    let input = stream(6 * DESCRIPTOR_BYTES);
    let mut samples = vec![0; RING_BYTES];
    samples[..DESCRIPTOR_BYTES].copy_from_slice(&input[..DESCRIPTOR_BYTES]);
    // One full descriptor does not start the DMA.
    assert!(!can_start(DESCRIPTOR_BYTES, DESCRIPTOR_BYTES));
    samples[DESCRIPTOR_BYTES..2 * DESCRIPTOR_BYTES]
        .copy_from_slice(&input[DESCRIPTOR_BYTES..2 * DESCRIPTOR_BYTES]);
    assert!(can_start(2 * DESCRIPTOR_BYTES, DESCRIPTOR_BYTES));
    let mut ring = Ring::start(samples, 2 * DESCRIPTOR_BYTES);
    let mut position = 2 * DESCRIPTOR_BYTES;
    let mut written = position;
    let mut sent = Vec::new();

    // The DMA loads descriptor 1 before the late writer links descriptor 2.
    ring.send_descriptor(&mut sent);
    let count = ring.push(&input[written..written + DESCRIPTOR_BYTES]);
    written += count;
    position = (position + count) % RING_BYTES;
    ring.send_descriptor(&mut sent);
    assert!(ring.loaded.is_none());

    // The writer fills the ring. Every descriptor is now owned by the DMA,
    // which is stopped: without recovery, the stream would stall here.
    loop {
        let count = ring.push(&input[written..]);
        if count == 0 {
            break;
        }
        written += count;
        position = (position + count) % RING_BYTES;
    }
    assert_eq!(written, input.len());
    assert_eq!(ring.available(), 0);

    let (samples, unsent) = ring.recover(position);
    assert_eq!(unsent, RING_BYTES);
    assert!(can_start(unsent, DESCRIPTOR_BYTES));
    let mut ring = Ring::start(samples, unsent);
    while ring.loaded.is_some() {
        ring.send_descriptor(&mut sent);
    }
    assert_eq!(sent, input);
}

#[test]
fn a_partly_filled_descriptor_survives_an_underrun() {
    let input = stream(3 * DESCRIPTOR_BYTES);
    let filled = 2 * DESCRIPTOR_BYTES + 96;
    let mut samples = vec![0; RING_BYTES];
    samples[..filled].copy_from_slice(&input[..filled]);
    let mut ring = Ring::start(samples, filled);
    let mut sent = Vec::new();
    ring.send_descriptor(&mut sent);
    ring.send_descriptor(&mut sent);

    // The DMA ran out. The 96 bytes of descriptor 2 wait for more samples.
    let (mut samples, unsent) = ring.recover(filled);
    assert_eq!(unsent, 96);
    assert!(!can_start(unsent, DESCRIPTOR_BYTES));
    let rest = input.len() - filled;
    samples[unsent..unsent + rest].copy_from_slice(&input[filled..]);
    let mut ring = Ring::start(samples, unsent + rest);
    while ring.loaded.is_some() {
        ring.send_descriptor(&mut sent);
    }
    // The last descriptor is full, so every sample is sent.
    assert_eq!(sent, input);
}

/// Frame sizes in memory of every accepted configuration.
fn frame_sizes() -> Vec<usize> {
    let mut sizes = Vec::new();
    for slot_bits in [8, 16, 32] {
        for channels in 1..=MAXIMUM_CHANNELS {
            if bit_clock_divider(slot_bits, channels).is_none() {
                continue;
            }
            for sample_bits in [8, 16, 24, 32]
                .into_iter()
                .filter(|&bits| bits <= slot_bits)
            {
                sizes.push(usize::from(channels) * usize::from(sample_bits / 8));
            }
        }
    }
    sizes
}

#[test]
fn each_descriptor_holds_whole_frames() {
    let sizes = frame_sizes();
    assert!(sizes.contains(&3) && sizes.contains(&6));
    for size in &sizes {
        assert!(FRAME_ALIGNMENT.is_multiple_of(*size));
    }
    assert!(is_valid_buffer_size(DESCRIPTORS * DESCRIPTOR_BYTES));
    for refused in [0, 1000, 4096, 16_224] {
        assert!(!is_valid_buffer_size(refused));
    }
    for buffer_bytes in (1..=16_128).filter(|&bytes| is_valid_buffer_size(bytes)) {
        for size in &sizes {
            assert!((buffer_bytes / DESCRIPTORS).is_multiple_of(*size));
        }
    }
}

#[test]
fn six_byte_frames_restart_at_the_start_of_a_frame() {
    // 24-bit stereo in 32-bit slots. 1,024-byte descriptors would restart
    // at byte 2 of a frame after two descriptors.
    const FRAME: usize = 6;
    assert_ne!((2 * 1024) % FRAME, 0);
    // Each byte holds its offset in the frame.
    let input: Vec<u8> = (0..4 * DESCRIPTOR_BYTES)
        .map(|index| (index % FRAME) as u8)
        .collect();
    let filled = 2 * DESCRIPTOR_BYTES + 10 * FRAME;
    let mut samples = vec![0; RING_BYTES];
    samples[..filled].copy_from_slice(&input[..filled]);
    let mut ring = Ring::start(samples, filled);
    let mut sent = Vec::new();
    ring.send_descriptor(&mut sent);
    ring.send_descriptor(&mut sent);

    let (mut samples, unsent) = ring.recover(filled);
    // The transmitter takes the first byte of the ring as the first byte of
    // a frame.
    assert_eq!((filled - unsent) % FRAME, 0);
    assert_eq!(samples[0], 0);
    let rest = input.len() - filled;
    samples[unsent..unsent + rest].copy_from_slice(&input[filled..]);
    let mut ring = Ring::start(samples, unsent + rest);
    while ring.loaded.is_some() {
        ring.send_descriptor(&mut sent);
    }
    assert_eq!(sent.len() % FRAME, 0);
    assert_eq!(sent, input[..sent.len()]);
}
