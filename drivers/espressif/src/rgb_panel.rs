//! Parallel RGB (DPI) panel driver over esp-hal's LCD_CAM peripheral with one
//! PSRAM frame buffer (feature `rgb-panel`, ESP32-S3; untested on hardware,
//! platforms#657). Implements `DirectCharacterDevice`, writes back 64-byte
//! cache lines after each area copy.
//!
//! An underrun of the DMA engine shifts the picture, and it stays shifted until
//! [`RgbPanel::restart`]. A flash read, a flash write and other PSRAM traffic can
//! cause an underrun. The driver does not detect it, and no firmware code calls
//! [`RgbPanel::restart`] yet (platforms#657).

use core::{
    cell::UnsafeCell,
    ptr::NonNull,
    sync::atomic::{AtomicBool, Ordering, fence},
    task::{Context, Poll},
};

use device::screen::{Area, GET_DENSITY, GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use drivers_shared::devices::screen::check_area;
use esp_hal::{
    Blocking,
    dma::{
        BurstSize, DmaConfigError, DmaDescriptor, DmaError, DmaTxBuffer, Preparation,
        aligned::DmaAlignedRef,
    },
    gpio::Level,
    lcd_cam::{
        DmaConfig, DmaExternalBurst, DmaPriority,
        lcd::{
            ClockMode, Phase, Polarity,
            dpi::{Config as DpiConfiguration, ConfigError, Dpi, DpiTransfer, Format, FrameTiming},
        },
    },
    time::Rate,
};
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use io_error::Kind;
use shared::AnyByLayout;

mod logic;
pub use logic::*;

const INTERNAL_DATA_RAM: core::ops::Range<usize> = 0x3FC8_8000..0x3FD0_0000;

fn is_internal(start: usize, length: usize) -> bool {
    INTERNAL_DATA_RAM.contains(&start)
        && start
            .checked_add(length)
            .is_some_and(|end| end <= INTERNAL_DATA_RAM.end)
}

/// Builds esp-hal's DPI configuration from a board's [`PanelTiming`].
pub fn dpi_configuration(timing: &PanelTiming) -> Result<DpiConfiguration, TimingError> {
    use {Phase::*, Polarity::*};
    timing.bandwidth()?;
    let (x, y) = (timing.horizontal, timing.vertical);
    let idle = |active_low| if active_low { Level::High } else { Level::Low };
    let polarity = if timing.pixel_clock_idle_high {
        IdleHigh
    } else {
        IdleLow
    };
    let phase = if timing.pixel_clock_active_negative {
        ShiftHigh
    } else {
        ShiftLow
    };
    Ok(DpiConfiguration::default()
        .with_frequency(Rate::from_hz(timing.pixel_clock_hertz))
        .with_clock_mode(ClockMode { polarity, phase })
        .with_format(Format {
            enable_2byte_mode: true,
            ..Format::default()
        })
        .with_timing(FrameTiming {
            horizontal_total_width: x.total() as usize,
            horizontal_blank_front_porch: x.blank_before_active() as usize,
            horizontal_active_width: usize::from(x.active),
            vertical_total_height: y.total() as usize,
            vertical_blank_front_porch: y.blank_before_active() as usize,
            vertical_active_height: usize::from(y.active),
            vsync_width: usize::from(y.synchronization_width),
            hsync_width: usize::from(x.synchronization_width),
            hsync_position: 0,
        })
        .with_vsync_idle_level(idle(timing.vertical_synchronization_active_low))
        .with_hsync_idle_level(idle(timing.horizontal_synchronization_active_low))
        .with_de_idle_level(idle(timing.data_enable_active_low)))
}

#[derive(Debug)]
pub enum RgbPanelError {
    Timing(TimingError),
    Clock(ConfigError),
    DmaConfiguration(DmaConfigError),
    InvalidDescriptors,
    InvalidFrameBuffer,
    Dma(DmaError),
    Busy,
    Unavailable,
}

type PanelResult<T> = Result<T, RgbPanelError>;

struct CircularFrameBuffer {
    head: *mut DmaDescriptor,
    accesses_psram: bool,
}

// SAFETY: only `State` behind `RgbPanel::busy` starts and stops transfers.
unsafe impl Send for CircularFrameBuffer {}

// SAFETY: descriptors and frame buffer are `'static`, linked in a fixed circle
// before start and never re-linked while DMA runs. GDMA only reads the frame.
unsafe impl DmaTxBuffer for CircularFrameBuffer {
    type View = Self;
    type Final = Self;

    fn prepare(&mut self) -> Preparation {
        Preparation {
            start: self.head,
            accesses_psram: self.accesses_psram,
            burst_align: Some(BurstSize::Size64),
            check_owner: Some(false),
            auto_write_back: false,
        }
    }

    fn into_view(self) -> Self {
        self
    }
    fn from_view(view: Self) -> Self {
        view
    }
}

enum Scanout {
    Running(DpiTransfer<'static, CircularFrameBuffer, Blocking>),
    Paused(Dpi<'static, Blocking>, CircularFrameBuffer),
}

struct State {
    scanout: Option<Scanout>,
    area: Area,
    frame_buffer: NonNull<[u8]>,
    accesses_psram: bool,
}

// SAFETY: `State` is the only owner of the exclusive `'static` slice behind
// `frame_buffer`, of the `Dpi` driver and of the descriptor pointer in `scanout`.
// None of them is bound to a core or to a thread in blocking mode.
unsafe impl Send for State {}

impl State {
    fn stop(&mut self) -> PanelResult<(Dpi<'static, Blocking>, CircularFrameBuffer)> {
        match self.scanout.take().ok_or(RgbPanelError::Unavailable)? {
            Scanout::Running(transfer) => Ok(transfer.stop()),
            Scanout::Paused(dpi, buffer) => Ok((dpi, buffer)),
        }
    }

    fn restart(&mut self) -> PanelResult<()> {
        let (dpi, buffer) = self.stop()?;
        match dpi.send(true, buffer) {
            Ok(transfer) => {
                self.scanout = Some(Scanout::Running(transfer));
                Ok(())
            }
            Err((error, dpi, buffer)) => {
                self.scanout = Some(Scanout::Paused(dpi, buffer));
                Err(RgbPanelError::Dma(error))
            }
        }
    }
}

/// Xila screen device for an ESP32-S3 parallel RGB panel with one frame buffer.
///
/// Call [`RgbPanel::pause`] and [`RgbPanel::restart`] on the core and in the
/// executor of the graphics subsystem, never in an interrupt. A `write` during
/// one of these calls fails with `ResourceBusy`, and the graphics subsystem
/// does not draw this area again.
pub struct RgbPanel {
    resolution: Point,
    density: u16,
    busy: AtomicBool,
    state: UnsafeCell<State>,
}

// SAFETY: `busy` serializes every access to `state` without masking interrupts.
unsafe impl Sync for RgbPanel {}

impl RgbPanel {
    /// Starts continuous scanout within the 80 MHz octal PSRAM bandwidth limit.
    pub fn new(
        mut dpi: Dpi<'static, Blocking>,
        timing: PanelTiming,
        frame_buffer: &'static mut [u8],
        descriptors: &'static mut [DmaDescriptor],
    ) -> PanelResult<Self> {
        use RgbPanelError as Error;
        let limit = OCTAL_PSRAM_PEAK_LIMIT_BYTES_PER_SECOND;
        timing.check_bandwidth(limit).map_err(Error::Timing)?;
        let padded = timing.padded_frame_buffer_bytes();
        let Some(frame) = frame_buffer.get_mut(..padded) else {
            return Err(Error::InvalidFrameBuffer);
        };
        let start = frame.as_ptr() as usize;
        let tail = &frame[padded - FRAME_BUFFER_ALIGNMENT..];
        if !start.is_multiple_of(FRAME_BUFFER_ALIGNMENT)
            || DmaAlignedRef::new(frame as &[u8]).is_err()
            || DmaAlignedRef::new(tail).is_err()
        {
            return Err(Error::InvalidFrameBuffer);
        }
        let accesses_psram = !is_internal(start, padded);
        let descriptor_bytes = size_of_val(descriptors);
        if descriptors.len() < timing.descriptor_count()
            || !is_internal(descriptors.as_ptr() as usize, descriptor_bytes)
        {
            return Err(Error::InvalidDescriptors);
        }

        let configuration = dpi_configuration(&timing).map_err(Error::Timing)?;
        dpi.apply_config(&configuration).map_err(Error::Clock)?;
        let dma = DmaConfig::default()
            .with_external_burst(DmaExternalBurst::Size64)
            .with_priority(DmaPriority::Priority9);
        dpi.apply_dma_config(&dma)
            .map_err(Error::DmaConfiguration)?;
        frame.fill(0);
        if accesses_psram {
            fence(Ordering::Release);
            let aligned = DmaAlignedRef::new(frame as &[u8]);
            aligned.map_err(|_| Error::InvalidFrameBuffer)?.writeback();
        }
        let frame_buffer = NonNull::from(frame);
        let frame_pointer = frame_buffer.cast::<u8>().as_ptr();
        let (count, head) = (descriptors.len(), descriptors.as_mut_ptr());
        plan_descriptor_chain(timing.frame_bytes(), count, |index, entry| {
            let mut descriptor = DmaDescriptor::EMPTY;
            descriptor.set_size(entry.length);
            descriptor.set_length(entry.length);
            descriptor.reset_for_tx(false);
            // SAFETY: offsets lie in `frame_bytes` and indices in `0..count`.
            unsafe {
                descriptor.buffer = frame_pointer.add(entry.offset);
                descriptor.next = head.add(entry.next_index);
                head.add(index).write(descriptor);
            }
        })
        .map_err(|_| Error::InvalidDescriptors)?;
        fence(Ordering::Release);
        let transfer = dpi
            .send(
                true,
                CircularFrameBuffer {
                    head,
                    accesses_psram,
                },
            )
            .map_err(|(error, _, _)| Error::Dma(error))?;
        let (x, y) = (timing.horizontal, timing.vertical);
        Ok(Self {
            resolution: Point::new(x.active as i16, y.active as i16),
            density: 0,
            busy: AtomicBool::new(false),
            state: UnsafeCell::new(State {
                scanout: Some(Scanout::Running(transfer)),
                area: Area::default(),
                frame_buffer,
                accesses_psram,
            }),
        })
    }

    fn with_state<R, E>(
        &self,
        busy: E,
        run: impl FnOnce(&mut State) -> Result<R, E>,
    ) -> Result<R, E> {
        if self.busy.swap(true, Ordering::Acquire) {
            return Err(busy);
        }
        // SAFETY: `busy` was clear, so no other caller accesses `state`.
        let result = run(unsafe { &mut *self.state.get() });
        self.busy.store(false, Ordering::Release);
        result
    }

    pub fn with_density(mut self, density: u16) -> Self {
        self.density = density;
        self
    }

    /// Stops the scanout with `DpiTransfer::stop`.
    ///
    /// Returns [`RgbPanelError::Busy`] during another call on the panel: the
    /// scanout did not change, so call again. See [`RgbPanel`] for the context.
    pub fn pause(&self) -> PanelResult<()> {
        self.with_state(RgbPanelError::Busy, |state| {
            let (dpi, buffer) = state.stop()?;
            state.scanout = Some(Scanout::Paused(dpi, buffer));
            Ok(())
        })
    }

    /// Starts or restarts the scanout from pixel `(0, 0)` with `Dpi::send`.
    ///
    /// A call in the middle of a frame cuts this frame. Returns
    /// [`RgbPanelError::Busy`] during another call on the panel: the picture stays
    /// as it was, so call again. See [`RgbPanel`] for the context.
    pub fn restart(&self) -> PanelResult<()> {
        self.with_state(RgbPanelError::Busy, State::restart)
    }
}

impl DirectBaseOperations for RgbPanel {
    fn read(&self, _: &mut Context<'_>, _: &mut [u8], _: Size) -> Poll<io_error::Result<usize>> {
        Poll::Ready(Err(Kind::Unsupported))
    }

    fn write(&self, _: &mut Context<'_>, buffer: &[u8], _: Size) -> Poll<io_error::Result<usize>> {
        file_system::ready(|| {
            self.with_state(Kind::ResourceBusy, |state| {
                let (left, top) = state.area.get_point_1().split();
                let bounds = AreaBounds {
                    left: left as usize,
                    top: top as usize,
                    width: usize::from(state.area.get_width()),
                    height: usize::from(state.area.get_height()),
                };
                let (width, height) = self.resolution.split();
                // SAFETY: `busy` serializes CPU access and GDMA only reads.
                let frame = unsafe { state.frame_buffer.as_mut() };
                copy_area_rgb565(frame, width as usize, height as usize, bounds, buffer)
                    .map_err(|_| Kind::InvalidArgument)?;
                if state.accesses_psram {
                    fence(Ordering::Release);
                    let mut valid = true;
                    for_each_writeback_range(width as usize, bounds, frame.len(), |start, end| {
                        let aligned = DmaAlignedRef::new(&frame[start..end]);
                        valid &= aligned.inspect(DmaAlignedRef::writeback).is_ok();
                    });
                    if !valid {
                        return Err(Kind::InputOutput);
                    }
                }
                Ok(buffer.len())
            })
        })
    }

    fn control(
        &self,
        _: &mut Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> Poll<io_error::Result<()>> {
        file_system::ready(|| match command {
            SET_DRAWING_AREA::IDENTIFIER => {
                let area = *SET_DRAWING_AREA::cast_input(input)?;
                check_area(&area, &self.resolution)?;
                self.with_state(Kind::ResourceBusy, |state| {
                    state.area = area;
                    Ok(())
                })
            }
            GET_RESOLUTION::IDENTIFIER => {
                *GET_RESOLUTION::cast_output(output)? = self.resolution;
                Ok(())
            }
            GET_DENSITY::IDENTIFIER if self.density > 0 => {
                *GET_DENSITY::cast_output(output)? = self.density;
                Ok(())
            }
            WAS_RESIZED::IDENTIFIER => {
                *WAS_RESIZED::cast_output(output)? = 0;
                Ok(())
            }
            _ => Err(Kind::Unsupported),
        })
    }
}

impl MountOperations for RgbPanel {}
impl DirectCharacterDevice for RgbPanel {}
