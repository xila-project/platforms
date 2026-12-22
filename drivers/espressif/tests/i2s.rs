//! Host tests of the ESP32-S3 I2S transmitter rules: the bit clock divider and
//! the circular DMA ring, before and after the transmitter stopped. The ring
//! tests run the write and start logic of the driver on a model of the DMA.

#[path = "../src/peripherals/i2s/logic.rs"]
mod logic;

use logic::{
    DESCRIPTORS, Descriptors, FRAME_ALIGNMENT, MAXIMUM_CHANNELS, Queue, bit_clock_divider,
    can_start, free_bytes, is_valid_buffer_size, queue, resumes_after_stop, start_descriptor,
    write, write_result,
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
fn the_dma_starts_with_half_the_ring() {
    for (descriptors, resume, starts) in [
        (0, false, false),
        (3, false, false),
        (4, false, true),
        (8, false, true),
        // After a stop before full descriptors, one is enough.
        (0, true, false),
        (1, true, true),
    ] {
        let queue = Queue {
            first: 0,
            descriptors,
        };
        assert_eq!(can_start(queue, resume), starts);
    }
}

#[test]
fn the_queue_ends_at_the_write_position() {
    let none = [false; DESCRIPTORS];
    let mut two = none;
    two[1] = true;
    two[2] = true;
    for (dma_owned, position, first, descriptors) in [
        // Every descriptor was sent. A partly filled one does not count.
        (none, 2 * 1024 + 100, 2, 0),
        // Descriptors 1 and 2 wait for the DMA.
        (two, 3 * 1024 + 10, 1, 2),
        // The whole ring waits, and the next descriptor to fill is 2.
        ([true; DESCRIPTORS], 2 * 1024, 2, DESCRIPTORS),
        (none, 0, 0, 0),
    ] {
        assert_eq!(
            queue(dma_owned, position, 1024),
            Queue { first, descriptors }
        );
    }
}

#[test]
fn free_bytes_end_at_a_descriptor_of_the_dma() {
    let mut dma_owned = [false; DESCRIPTORS];
    assert_eq!(free_bytes(dma_owned, 100, 1024), DESCRIPTORS * 1024 - 100);
    dma_owned[3] = true;
    assert_eq!(free_bytes(dma_owned, 1024, 1024), 2 * 1024);
    assert_eq!(free_bytes(dma_owned, 3 * 1024, 1024), 0);
}

/// The descriptor of a 4,032-byte ring.
const DESCRIPTOR_BYTES: usize = 504;
const RING_BYTES: usize = DESCRIPTORS * DESCRIPTOR_BYTES;

/// A model of the circular ring and of the DMA. The DMA reads the owner bit
/// of a descriptor while it sends the descriptor before it, and stops after
/// that one when the CPU owned the descriptor then.
struct Ring {
    samples: Vec<u8>,
    dma_owned: [bool; DESCRIPTORS],
    /// The write position of the CPU.
    position: usize,
    /// The descriptor that the DMA sends, and the owner bit of the next
    /// descriptor that it read.
    loaded: Option<(usize, bool)>,
}

impl Descriptors for Ring {
    fn owned_by_dma(&self, index: usize) -> bool {
        self.dma_owned[index]
    }

    unsafe fn region(&mut self, index: usize, offset: usize) -> &mut [u8] {
        assert!(!self.dma_owned[index]);
        &mut self.samples[index * DESCRIPTOR_BYTES + offset..(index + 1) * DESCRIPTOR_BYTES]
    }

    fn give_to_dma(&mut self, index: usize) {
        self.dma_owned[index] = true;
    }
}

impl Ring {
    fn new() -> Self {
        Self {
            samples: vec![0; RING_BYTES],
            dma_owned: [false; DESCRIPTORS],
            position: 0,
            loaded: None,
        }
    }

    /// Writes `data` with the logic of `State::write_with`.
    fn write(&mut self, data: &[u8]) -> usize {
        let mut position = self.position;
        let mut read = 0;
        let written = write(self, &mut position, DESCRIPTOR_BYTES, &mut |region| {
            let count = region.len().min(data.len() - read);
            region[..count].copy_from_slice(&data[read..read + count]);
            read += count;
            count
        });
        self.position = position;
        written
    }

    /// Starts the DMA with the logic of `State::start_transfer`.
    fn start(&mut self, resume: bool) -> bool {
        let Some(first) = start_descriptor(self, self.position, DESCRIPTOR_BYTES, resume) else {
            return false;
        };
        let next = (first + 1) % DESCRIPTORS;
        self.loaded = Some((first, self.dma_owned[next]));
        true
    }

    /// The DMA sends the loaded descriptor, gives it back to the CPU and
    /// loads the next one if the DMA owned it when it was read.
    fn send_descriptor(&mut self, sent: &mut Vec<u8>) {
        let (index, next_owned) = self.loaded.expect("the DMA is stopped");
        let start = index * DESCRIPTOR_BYTES;
        sent.extend_from_slice(&self.samples[start..start + DESCRIPTOR_BYTES]);
        self.dma_owned[index] = false;
        let next = (index + 1) % DESCRIPTORS;
        self.loaded = next_owned.then(|| (next, self.dma_owned[(next + 1) % DESCRIPTORS]));
    }

    fn send_all(&mut self, sent: &mut Vec<u8>) {
        while self.loaded.is_some() {
            self.send_descriptor(sent);
        }
    }
}

fn stream(length: usize) -> Vec<u8> {
    (0..length).map(|index| (index % 251) as u8).collect()
}

/// The writer fills descriptor 4 after the DMA read it: the DMA stops after
/// descriptor 3. The restart sends the descriptors that the writer filled,
/// in order, and nothing twice (finding of platforms#534).
fn late_writer(input: &[u8]) -> Vec<u8> {
    let mut ring = Ring::new();
    let mut sent = Vec::new();
    assert_eq!(
        ring.write(&input[..3 * DESCRIPTOR_BYTES]),
        3 * DESCRIPTOR_BYTES
    );
    // Three full descriptors do not start the DMA.
    assert!(!ring.start(false));
    let mut written = 3 * DESCRIPTOR_BYTES;
    written += ring.write(&input[written..4 * DESCRIPTOR_BYTES]);
    assert!(ring.start(false));
    for _ in 0..3 {
        ring.send_descriptor(&mut sent);
    }
    // The DMA sends descriptor 3 and has read the owner bit of descriptor 4.
    written += ring.write(&input[written..]);
    assert_eq!(
        free_bytes(ring.dma_owned, ring.position, DESCRIPTOR_BYTES),
        0
    );
    ring.send_descriptor(&mut sent);
    assert!(ring.loaded.is_none());

    assert!(ring.start(false));
    ring.send_all(&mut sent);
    assert_eq!(written, input.len());
    sent
}

#[test]
fn descriptors_filled_after_the_dma_read_them_are_sent_after_the_restart() {
    let input = stream(11 * DESCRIPTOR_BYTES);
    assert_eq!(late_writer(&input), input);
}

#[test]
fn descriptors_queued_at_a_stop_restart_without_half_the_ring() {
    let input = stream(6 * DESCRIPTOR_BYTES);
    let mut ring = Ring::new();
    let mut sent = Vec::new();
    ring.write(&input[..4 * DESCRIPTOR_BYTES]);
    assert!(ring.start(false));
    for _ in 0..3 {
        ring.send_descriptor(&mut sent);
    }
    // The DMA has read the owner bit of descriptor 4 before the writer
    // filled descriptors 4 and 5, so it stops after descriptor 3.
    ring.write(&input[4 * DESCRIPTOR_BYTES..]);
    ring.send_descriptor(&mut sent);
    assert!(ring.loaded.is_none());

    // Two descriptors are less than half the ring. They continue the stream,
    // so they start without more samples.
    let resume = resumes_after_stop(&ring, ring.position, DESCRIPTOR_BYTES);
    assert!(resume);
    assert!(!ring.start(false));
    assert!(ring.start(resume));
    ring.send_all(&mut sent);
    assert_eq!(sent, input);
}

#[test]
fn a_partly_filled_descriptor_survives_an_underrun() {
    let input = stream(8 * DESCRIPTOR_BYTES);
    let mut ring = Ring::new();
    let mut sent = Vec::new();
    let filled = 4 * DESCRIPTOR_BYTES + 96;
    assert_eq!(ring.write(&input[..filled]), filled);
    assert!(ring.start(false));
    ring.send_all(&mut sent);

    // The DMA ran out. The 96 bytes of descriptor 4 wait for more samples,
    // and the next start waits for half the ring again.
    assert!(!resumes_after_stop(&ring, ring.position, DESCRIPTOR_BYTES));
    assert!(!ring.start(false));
    assert_eq!(ring.write(&input[filled..]), input.len() - filled);
    assert!(ring.start(false));
    ring.send_all(&mut sent);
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
    for refused in [1000, 4096] {
        assert!(!is_valid_buffer_size(refused));
    }
    for buffer_bytes in (1..=33_000).filter(|&bytes| is_valid_buffer_size(bytes)) {
        for size in &sizes {
            assert!((buffer_bytes / DESCRIPTORS).is_multiple_of(*size));
        }
    }
}

#[test]
fn buffer_sizes_have_a_minimum_and_a_maximum() {
    // At least 96 bytes in each descriptor, at most 4,080 bytes.
    for refused in [0, 192, 384, 576, 32_832] {
        assert!(!is_valid_buffer_size(refused), "{refused}");
    }
    for accepted in [768, 4032, 16_320, 32_640] {
        assert!(is_valid_buffer_size(accepted), "{accepted}");
    }
}

#[test]
fn six_byte_frames_restart_at_the_start_of_a_frame() {
    // 24-bit stereo in 32-bit slots. 1,024-byte descriptors would restart
    // at byte 4 of a frame after one descriptor.
    const FRAME: usize = 6;
    assert_ne!(1024 % FRAME, 0);
    // Each byte holds its offset in the frame.
    let input: Vec<u8> = (0..11 * DESCRIPTOR_BYTES)
        .map(|index| (index % FRAME) as u8)
        .collect();
    let sent = late_writer(&input);
    // The transmitter takes the first byte of each start as the first byte
    // of a frame, and each start is at a descriptor.
    for descriptor in sent.chunks(DESCRIPTOR_BYTES) {
        assert_eq!(descriptor[0], 0);
    }
    assert_eq!(sent, input);
}

#[test]
fn a_write_reports_accepted_samples_when_the_start_fails() {
    assert_eq!(write_result::<()>(0, Ok(())), Ok(0));
    assert_eq!(write_result(0, Err(())), Err(()));
    // The samples are in the ring: the caller must not send them again.
    assert_eq!(write_result(1008, Err(())), Ok(1008));
    assert_eq!(write_result::<()>(1008, Ok(())), Ok(1008));
}
