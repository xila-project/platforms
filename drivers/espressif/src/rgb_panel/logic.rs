//! Pure logic for the ESP32-S3 parallel RGB panel driver.

use core::{future::Future, num::NonZeroU8};

pub const BYTES_PER_PIXEL: usize = 2;
/// Alignment in bytes for ESP32-S3 data cache lines and 64-byte PSRAM bursts.
pub const FRAME_BUFFER_ALIGNMENT: usize = 64;
/// Bytes per DMA descriptor (`4096 - 64`), aligned to `FRAME_BUFFER_ALIGNMENT`.
pub const DESCRIPTOR_CHUNK_SIZE: usize = 4096 - FRAME_BUFFER_ALIGNMENT;
pub const MAXIMUM_PIXEL_CLOCK_HERTZ: u32 = 40_000_000;
/// Peak active-line limit for direct GDMA from 80 MHz octal PSRAM (20 MHz).
pub const OCTAL_PSRAM_PEAK_LIMIT_BYTES_PER_SECOND: u64 = 40_000_000;
/// Recommended peak active-line rate for 80 MHz octal PSRAM (16 MHz).
pub const OCTAL_PSRAM_RECOMMENDED_BYTES_PER_SECOND: u64 = 32_000_000;

/// Horizontal (pixel clocks) or vertical (lines) panel timing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisTiming {
    pub active: u16,
    pub synchronization_width: u16,
    pub back_porch: u16,
    pub front_porch: u16,
}

impl AxisTiming {
    pub const fn blank_before_active(self) -> u32 {
        self.synchronization_width as u32 + self.back_porch as u32
    }

    pub const fn total(self) -> u32 {
        self.blank_before_active() + self.active as u32 + self.front_porch as u32
    }

    const fn valid_blanking(self, maximum_blank: u32, maximum_total: u32) -> bool {
        self.synchronization_width > 0
            && self.synchronization_width <= 128
            && self.front_porch > 0
            && self.blank_before_active() <= maximum_blank
            && self.total() <= maximum_total
    }
}

/// Timing and polarity settings of one parallel RGB panel, supplied by a board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelTiming {
    pub horizontal: AxisTiming,
    pub vertical: AxisTiming,
    pub pixel_clock_hertz: u32,
    /// HSYNC is low during the pulse.
    pub horizontal_synchronization_active_low: bool,
    /// VSYNC is low during the pulse.
    pub vertical_synchronization_active_low: bool,
    /// DE is low while the data is valid.
    pub data_enable_active_low: bool,
    /// The panel reads the data on the falling clock edge (`PCLK` active negative
    /// in a data sheet). `true` selects `Phase::ShiftHigh` in esp-hal.
    pub pixel_clock_active_negative: bool,
    /// The level of `PCLK` when idle. `true` selects `Polarity::IdleHigh`.
    pub pixel_clock_idle_high: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimingError {
    InvalidActiveDimensions,
    InvalidHorizontalBlanking,
    InvalidVerticalBlanking,
    InvalidPixelClock,
    BandwidthExceeded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bandwidth {
    pub peak_bytes_per_second: u64,
    pub average_bytes_per_second: u64,
    pub refresh_rate_millihertz: u64,
}

impl PanelTiming {
    pub const fn frame_bytes(&self) -> usize {
        (self.horizontal.active as usize)
            .saturating_mul(self.vertical.active as usize)
            .saturating_mul(BYTES_PER_PIXEL)
    }

    pub const fn padded_frame_buffer_bytes(&self) -> usize {
        self.frame_bytes().next_multiple_of(FRAME_BUFFER_ALIGNMENT)
    }

    pub const fn descriptor_count(&self) -> usize {
        self.frame_bytes().div_ceil(DESCRIPTOR_CHUNK_SIZE)
    }

    /// Validates ESP32-S3 LCD_CAM register limits and computes scanout rates.
    pub const fn bandwidth(&self) -> Result<Bandwidth, TimingError> {
        use TimingError::*;
        let (x, y) = (self.horizontal, self.vertical);
        if x.active == 0 || x.active > 4096 || y.active == 0 || y.active > 1024 {
            return Err(InvalidActiveDimensions);
        }
        if !x.valid_blanking(2048, 4096) {
            return Err(InvalidHorizontalBlanking);
        }
        if !y.valid_blanking(256, 1024) {
            return Err(InvalidVerticalBlanking);
        }
        if self.pixel_clock_hertz == 0 || self.pixel_clock_hertz > MAXIMUM_PIXEL_CLOCK_HERTZ {
            return Err(InvalidPixelClock);
        }
        let total = x.total() as u64 * y.total() as u64;
        let clock = self.pixel_clock_hertz as u64;
        Ok(Bandwidth {
            peak_bytes_per_second: clock * BYTES_PER_PIXEL as u64,
            average_bytes_per_second: (self.frame_bytes() as u64 * clock) / total,
            refresh_rate_millihertz: (clock * 1_000) / total,
        })
    }

    /// Validates timing and checks that peak active-line rate stays within `limit`.
    pub const fn check_bandwidth(&self, limit: u64) -> Result<Bandwidth, TimingError> {
        match self.bandwidth() {
            Ok(report) if report.peak_bytes_per_second <= limit => Ok(report),
            Ok(_) => Err(TimingError::BandwidthExceeded),
            Err(error) => Err(error),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DescriptorEntry {
    pub offset: usize,
    pub length: usize,
    pub next_index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DescriptorPlanError {
    EmptyFrame,
    InsufficientDescriptors,
}

/// Plans a circular descriptor chain covering `frame_bytes`.
pub fn plan_descriptor_chain(
    frame_bytes: usize,
    available: usize,
    mut emit: impl FnMut(usize, DescriptorEntry),
) -> Result<usize, DescriptorPlanError> {
    if frame_bytes == 0 {
        return Err(DescriptorPlanError::EmptyFrame);
    }
    let count = frame_bytes.div_ceil(DESCRIPTOR_CHUNK_SIZE);
    if available < count {
        return Err(DescriptorPlanError::InsufficientDescriptors);
    }
    let mut offset = 0;
    for index in 0..count {
        let length = (frame_bytes - offset).min(DESCRIPTOR_CHUNK_SIZE);
        let next_index = (index + 1) % count;
        emit(
            index,
            DescriptorEntry {
                offset,
                length,
                next_index,
            },
        );
        offset += length;
    }
    Ok(count)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AreaBounds {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AreaError {
    OutOfBounds,
    FrameBufferTooSmall,
    SourceTooShort,
}

/// Copies tightly packed RGB565 pixels from `source` into `frame_buffer`.
pub fn copy_area_rgb565(
    frame_buffer: &mut [u8],
    frame_width: usize,
    frame_height: usize,
    area: AreaBounds,
    source: &[u8],
) -> Result<(), AreaError> {
    let required = frame_width
        .checked_mul(frame_height)
        .and_then(|pixels| pixels.checked_mul(BYTES_PER_PIXEL));
    if required.is_none_or(|bytes| frame_buffer.len() < bytes) {
        return Err(AreaError::FrameBufferTooSmall);
    }
    let fits = |start: usize, span: usize, limit: usize| {
        span > 0 && start.checked_add(span).is_some_and(|end| end <= limit)
    };
    if !fits(area.left, area.width, frame_width) || !fits(area.top, area.height, frame_height) {
        return Err(AreaError::OutOfBounds);
    }
    let row_bytes = area.width * BYTES_PER_PIXEL;
    let source = source
        .get(..row_bytes * area.height)
        .ok_or(AreaError::SourceTooShort)?;
    let (stride, left_bytes) = (frame_width * BYTES_PER_PIXEL, area.left * BYTES_PER_PIXEL);
    for row in 0..area.height {
        let from = row * row_bytes;
        let to = (area.top + row) * stride + left_bytes;
        frame_buffer[to..to + row_bytes].copy_from_slice(&source[from..from + row_bytes]);
    }
    Ok(())
}

/// Emits 64-byte-aligned byte ranges `[start, end)` covering `area`,
/// merging touching or overlapping ranges across consecutive rows.
pub fn for_each_writeback_range(
    frame_width: usize,
    area: AreaBounds,
    frame_buffer_length: usize,
    mut emit: impl FnMut(usize, usize),
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let (mask, stride) = (FRAME_BUFFER_ALIGNMENT - 1, frame_width * BYTES_PER_PIXEL);
    let (left_bytes, row_bytes) = (area.left * BYTES_PER_PIXEL, area.width * BYTES_PER_PIXEL);
    let mut pending: Option<(usize, usize)> = None;
    for row in 0..area.height {
        let raw = (area.top + row) * stride + left_bytes;
        let start = raw & !mask;
        let end = (raw + row_bytes)
            .next_multiple_of(FRAME_BUFFER_ALIGNMENT)
            .min(frame_buffer_length);
        if start >= end {
            continue;
        }
        match &mut pending {
            Some((_, active_end)) if start <= *active_end => *active_end = (*active_end).max(end),
            Some((active_start, active_end)) => {
                emit(*active_start, *active_end);
                pending = Some((start, end));
            }
            None => pending = Some((start, end)),
        }
    }
    if let Some((start, end)) = pending {
        emit(start, end);
    }
}

/// A continuous scanout that [`keep_aligned`] restarts.
pub trait Realignable {
    type Error;

    /// Starts the scanout again at the first pixel of a frame.
    fn restart(&mut self) -> Result<(), Self::Error>;

    /// Completes at a vertical synchronization.
    fn wait_for_vsync(&mut self) -> impl Future<Output = ()>;
}

/// Restarts `scanout` at once, then after every `frames` complete frames.
/// Returns only when a restart fails.
pub async fn keep_aligned<T: Realignable>(scanout: &mut T, frames: NonZeroU8) -> T::Error {
    loop {
        if let Err(error) = scanout.restart() {
            return error;
        }
        // The restarted frame probably raises a vertical synchronization of its
        // own, so wait for one more. Else an interval of one can restart without
        // an end.
        for _ in 0..=frames.get() {
            scanout.wait_for_vsync().await;
        }
    }
}
