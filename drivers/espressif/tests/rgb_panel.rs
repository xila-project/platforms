//! Host unit tests for the ESP32-S3 parallel RGB panel driver pure logic.

#[path = "../src/rgb_panel/logic.rs"]
mod logic;

use core::{
    future::Future,
    num::NonZeroU8,
    pin::pin,
    task::{Context, Poll, Waker},
};
use logic::*;

/// Records the calls and fails the restart number `failing_restart`.
struct Recorder {
    calls: String,
    failing_restart: usize,
}

impl Realignable for Recorder {
    type Error = usize;

    fn restart(&mut self) -> Result<(), usize> {
        self.calls.push('R');
        let restarts = self.calls.matches('R').count();
        if restarts == self.failing_restart {
            return Err(restarts);
        }
        Ok(())
    }

    async fn wait_for_vsync(&mut self) {
        self.calls.push('v');
    }
}

#[test]
fn realignment_restarts_after_the_interval_until_a_restart_fails() {
    for (frames, expected) in [(1, "RvvRvvR"), (3, "RvvvvRvvvvR")] {
        let mut recorder = Recorder {
            calls: String::new(),
            failing_restart: 3,
        };
        let mut context = Context::from_waker(Waker::noop());
        let frames = NonZeroU8::new(frames).unwrap();
        let result = pin!(keep_aligned(&mut recorder, frames)).poll(&mut context);
        assert_eq!(result, Poll::Ready(3));
        assert_eq!(recorder.calls, expected);
    }
}

fn area([left, top, width, height]: [usize; 4]) -> AreaBounds {
    AreaBounds {
        left,
        top,
        width,
        height,
    }
}

fn panel(horizontal: [u16; 4], vertical: [u16; 4], pixel_clock_hertz: u32) -> PanelTiming {
    let axis = |[active, synchronization_width, back_porch, front_porch]: [u16; 4]| AxisTiming {
        active,
        synchronization_width,
        back_porch,
        front_porch,
    };
    PanelTiming {
        horizontal: axis(horizontal),
        vertical: axis(vertical),
        pixel_clock_hertz,
        horizontal_synchronization_active_low: true,
        vertical_synchronization_active_low: true,
        data_enable_active_low: false,
        pixel_clock_active_negative: true,
        pixel_clock_idle_high: false,
    }
}

fn plan(bytes: usize, available: usize) -> Result<Vec<DescriptorEntry>, DescriptorPlanError> {
    let mut entries = Vec::new();
    let count = plan_descriptor_chain(bytes, available, |index, entry| {
        assert_eq!(index, entries.len());
        entries.push(entry);
    })?;
    assert_eq!(count, entries.len());
    Ok(entries)
}

fn writeback(width: usize, bounds: [usize; 4]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    for_each_writeback_range(width, area(bounds), 768_000, |a, b| ranges.push((a, b)));
    ranges
}

#[test]
fn descriptor_chain_loops_and_checks_alignment_and_errors() {
    use DescriptorPlanError::*;
    let timing = panel([800, 4, 8, 8], [480, 4, 8, 8], 16_000_000);
    assert_eq!(timing.frame_bytes(), 768_000);
    assert_eq!(timing.descriptor_count(), 191);
    assert_eq!(timing.padded_frame_buffer_bytes(), 768_000);
    let entries = plan(768_000, 191).unwrap();
    assert_eq!(entries[190].length, 1_920);
    let mut total = 0;
    for (index, entry) in entries.iter().enumerate() {
        assert_eq!(entry.offset, total);
        assert!(entry.offset.is_multiple_of(FRAME_BUFFER_ALIGNMENT));
        assert!((1..=DESCRIPTOR_CHUNK_SIZE).contains(&entry.length));
        assert!(entry.length.is_multiple_of(BYTES_PER_PIXEL));
        assert_eq!(entry.next_index, (index + 1) % entries.len());
        total += entry.length;
    }
    assert_eq!(total, 768_000);
    let two = plan(DESCRIPTOR_CHUNK_SIZE * 2, 3).unwrap();
    assert_eq!((two[0].next_index, two[1].next_index), (1, 0));
    let single = plan(128, 1).unwrap();
    assert_eq!((single[0].length, single[0].next_index), (128, 0));
    assert_eq!(plan(0, 4), Err(EmptyFrame));
    assert_eq!(plan(768_000, 190), Err(InsufficientDescriptors));
}

#[test]
fn area_copy_and_writeback_ranges_match_expectations() {
    use AreaError::*;
    let (width, height) = (8, 6);
    let mut frame = vec![0xAA; width * height * BYTES_PER_PIXEL];
    let rectangle = area([2, 1, 3, 2]);
    let source = [1, 2, 3, 4, 5, 6, 11, 12, 13, 14, 15, 16];
    copy_area_rgb565(&mut frame, width, height, rectangle, &source).unwrap();
    assert_eq!(&frame[0..20], [0xAA; 20]);
    assert_eq!(&frame[20..26], [1, 2, 3, 4, 5, 6]);
    assert_eq!(&frame[26..36], [0xAA; 10]);
    assert_eq!(&frame[36..42], [11, 12, 13, 14, 15, 16]);
    assert_eq!(&frame[42..96], [0xAA; 54]);
    let band: Vec<u8> = (0u8..32).collect();
    copy_area_rgb565(&mut frame, width, height, area([0, 4, width, 2]), &band).unwrap();
    assert_eq!(&frame[64..96], band.as_slice());
    assert_eq!(&frame[48..64], [0xAA; 16]);
    let small = copy_area_rgb565(&mut frame[..30], width, height, rectangle, &source);
    assert_eq!(small, Err(FrameBufferTooSmall));
    let short = copy_area_rgb565(&mut frame, width, height, rectangle, &source[..11]);
    assert_eq!(short, Err(SourceTooShort));
    for bounds in [[0, 0, 0, 1], [0, 0, 1, 0], [7, 0, 2, 1], [0, 5, 1, 2]] {
        let result = copy_area_rgb565(&mut frame, width, height, area(bounds), &[0; 32]);
        assert_eq!(result, Err(OutOfBounds));
    }
    assert_eq!(writeback(800, [0, 10, 800, 40]), [(16_000, 80_000)]);
    let narrow = writeback(800, [30, 2, 4, 3]);
    assert_eq!(narrow, [(3_200, 3_328), (4_800, 4_928), (6_400, 6_528)]);
    assert!(writeback(800, [0, 0, 0, 4]).is_empty());
}

#[test]
fn bandwidth_and_timing_checks_match_octal_psram_limits() {
    use TimingError::*;
    let (horizontal, vertical, clock) = ([800, 4, 8, 8], [480, 4, 8, 8], 16_000_000);
    let timing = panel(horizontal, vertical, clock);
    assert_eq!(timing.horizontal.blank_before_active(), 12);
    assert_eq!(timing.vertical.blank_before_active(), 12);
    assert_eq!(
        (timing.horizontal.total(), timing.vertical.total()),
        (820, 500)
    );
    assert!(timing.horizontal_synchronization_active_low);
    assert!(timing.vertical_synchronization_active_low);
    assert!(!timing.data_enable_active_low);
    assert!(timing.pixel_clock_active_negative && !timing.pixel_clock_idle_high);
    let expected = Bandwidth {
        peak_bytes_per_second: 32_000_000,
        average_bytes_per_second: 29_970_731,
        refresh_rate_millihertz: 39_024,
    };
    let recommended = OCTAL_PSRAM_RECOMMENDED_BYTES_PER_SECOND;
    assert_eq!(timing.check_bandwidth(recommended), Ok(expected));
    let fast = panel(horizontal, vertical, 25_000_000);
    let limit = OCTAL_PSRAM_PEAK_LIMIT_BYTES_PER_SECOND;
    assert_eq!(fast.check_bandwidth(limit), Err(BandwidthExceeded));
    let over = MAXIMUM_PIXEL_CLOCK_HERTZ + 1;
    for (horizontal, vertical, rate, error) in [
        ([0, 4, 8, 8], vertical, clock, InvalidActiveDimensions),
        (horizontal, [1025, 4, 8, 8], clock, InvalidActiveDimensions),
        ([800, 129, 8, 8], vertical, clock, InvalidHorizontalBlanking),
        ([800, 4, 8, 0], vertical, clock, InvalidHorizontalBlanking),
        (horizontal, [480, 4, 253, 8], clock, InvalidVerticalBlanking),
        (horizontal, vertical, 0, InvalidPixelClock),
        (horizontal, vertical, over, InvalidPixelClock),
    ] {
        assert_eq!(panel(horizontal, vertical, rate).bandwidth(), Err(error));
    }
}
