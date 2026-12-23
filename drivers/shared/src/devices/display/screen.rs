use core::{
    cell::UnsafeCell,
    sync::atomic::{AtomicBool, Ordering},
    task::{Context, Poll},
};

use device::screen::{Area, GET_DENSITY, GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use embedded_hal::digital::OutputPin;
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use io_error::{Kind, Result};
use mipidsi::{
    Display,
    interface::{Interface, InterfacePixelFormat, NonBlockingInterface},
    models::Model,
};
use shared::AnyByLayout;

use super::LentPixels;
use crate::devices::screen::check_area;

/// Bytes per pixel in the panel's RGB565 wire format.
const BYTES_PER_PIXEL: usize = 2;

/// A cell that one caller at a time may use, without a critical section, so
/// that interrupts keep running during long transfers. A second, concurrent
/// caller gets [`Kind::ResourceBusy`].
struct Exclusive<T> {
    busy: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: `busy` gives one caller at a time access to `value`.
unsafe impl<T: Send> Sync for Exclusive<T> {}

impl<T> Exclusive<T> {
    const fn new(value: T) -> Self {
        Self {
            busy: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    fn with<R>(&self, function: impl FnOnce(&mut T) -> Result<R>) -> Result<R> {
        if self.busy.swap(true, Ordering::Acquire) {
            return Err(Kind::ResourceBusy);
        }
        // SAFETY: `busy` was clear, so this is the only reference until it is
        // cleared again below.
        let result = function(unsafe { &mut *self.value.get() });
        self.busy.store(false, Ordering::Release);
        result
    }
}

struct State<DisplayInterface: Interface, PanelModel: Model, ResetPin: OutputPin>
where
    PanelModel::ColorFormat: InterfacePixelFormat<DisplayInterface::Word>,
{
    display: Display<DisplayInterface, PanelModel, ResetPin>,
    area: Area,
}

/// A Xila screen device over a `mipidsi` display whose interface takes RGB565
/// in the panel's wire byte order.
///
/// LVGL renders in that byte order (`RGB565_SWAPPED` on little-endian chips),
/// so each flush is one `set_pixels_raw` call: one address window and one
/// write of LVGL's buffer.
///
/// With a [`NonBlockingInterface`], [`start_flush`](Self::start_flush) and
/// [`wait_for_flush`](Self::wait_for_flush) let LVGL render into a second draw
/// buffer while the interface sends the first one.
pub struct MipidsiScreenDevice<DisplayInterface: Interface, PanelModel: Model, ResetPin: OutputPin>
where
    PanelModel::ColorFormat: InterfacePixelFormat<DisplayInterface::Word>,
{
    resolution: Point,
    /// Dots per inch, or zero when the board does not give it.
    density: u16,
    state: Exclusive<State<DisplayInterface, PanelModel, ResetPin>>,
    /// Set after a transfer failed: later frames are dropped.
    failed: AtomicBool,
}

impl<DisplayInterface, PanelModel, ResetPin>
    MipidsiScreenDevice<DisplayInterface, PanelModel, ResetPin>
where
    DisplayInterface: Interface<Word = u8>,
    PanelModel: Model,
    PanelModel::ColorFormat: InterfacePixelFormat<u8>,
    ResetPin: OutputPin,
{
    /// Wraps an initialised display of `resolution` pixels, in its current
    /// orientation.
    pub fn new(
        display: Display<DisplayInterface, PanelModel, ResetPin>,
        resolution: Point,
    ) -> Self {
        Self {
            resolution,
            density: 0,
            state: Exclusive::new(State {
                display,
                area: Area::default(),
            }),
            failed: AtomicBool::new(false),
        }
    }

    /// Sets the pixel density of the panel in dots per inch. The user
    /// interface scales the size of its controls with it.
    pub fn with_density(mut self, density: u16) -> Self {
        self.density = density;
        self
    }

    /// Whether a transfer to the panel failed. The device then drops every
    /// frame, so that rendering, and the rest of the system, keep running.
    pub fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    /// A failed transfer drops this frame and the next ones rather than
    /// failing the flush: the panel stays as it is, and the other sessions
    /// keep running.
    fn fail(&self, error: impl core::fmt::Debug) {
        self.failed.store(true, Ordering::Release);
        log::error!("The screen stopped after a failed transfer: {error:?}");
    }
}

impl<DisplayInterface, PanelModel, ResetPin>
    MipidsiScreenDevice<DisplayInterface, PanelModel, ResetPin>
where
    DisplayInterface: NonBlockingInterface<Word = u8, Buffer = LentPixels>,
    PanelModel: Model,
    PanelModel::ColorFormat: InterfacePixelFormat<u8>,
    ResetPin: OutputPin,
{
    /// Starts to send `buffer` to `area`, without a copy. Returns `true` when
    /// the transfer started: call [`wait_for_flush`](Self::wait_for_flush)
    /// before the next use of `buffer`.
    ///
    /// # Safety
    ///
    /// When this returns `true`, `buffer` must stay valid and unmodified until
    /// [`wait_for_flush`](Self::wait_for_flush) returns.
    pub unsafe fn start_flush(&self, area: Area, buffer: &[u8]) -> bool {
        if self.has_failed() || check_area(&area, &self.resolution).is_err() {
            return false;
        }
        let pixels = usize::from(area.get_width()) * usize::from(area.get_height());
        let Some(data) = buffer.get(..pixels * BYTES_PER_PIXEL) else {
            return false;
        };
        let (start, end) = (area.get_point_1(), area.get_point_2());
        self.state
            .with(|state| {
                // SAFETY: the caller keeps `data` valid and unmodified until
                // `wait_for_flush` returns, after the end of the transfer.
                let pixels = unsafe { LentPixels::new(data) };
                let result = state.display.set_pixels_raw_start(
                    start.get_x() as u16,
                    start.get_y() as u16,
                    end.get_x() as u16,
                    end.get_y() as u16,
                    pixels,
                );
                if let Err(error) = &result {
                    self.fail(&error.error);
                }
                Ok(result.is_ok())
            })
            .unwrap_or(false)
    }

    /// Waits for the end of the transfer that
    /// [`start_flush`](Self::start_flush) started. While another caller uses
    /// the screen, it first waits for that caller.
    ///
    /// Do not call it from an interrupt handler: it cannot end while it
    /// preempts the holder of the screen.
    pub fn wait_for_flush(&self) {
        // The closure always succeeds, so an error means that the screen is
        // busy. The wait cannot be for this caller: the holder calls nothing
        // outside the panel driver, except the logger after `fail` set the
        // flag that ends this loop.
        while !self.has_failed()
            && self
                .state
                .with(|state| {
                    if let Err(error) = mipidsi::nb::block!(state.display.set_pixels_raw_wait()) {
                        self.fail(error);
                    }
                    Ok(())
                })
                .is_err()
        {
            core::hint::spin_loop();
        }
    }
}

impl<DisplayInterface, PanelModel, ResetPin> DirectBaseOperations
    for MipidsiScreenDevice<DisplayInterface, PanelModel, ResetPin>
where
    DisplayInterface: Interface<Word = u8> + Send,
    PanelModel: Model + Send,
    PanelModel::ColorFormat: InterfacePixelFormat<u8>,
    ResetPin: OutputPin + Send,
{
    fn read(&self, _: &mut Context<'_>, _: &mut [u8], _: Size) -> Poll<Result<usize>> {
        Poll::Ready(Err(Kind::Unsupported))
    }

    fn write(&self, _: &mut Context<'_>, buffer: &[u8], _: Size) -> Poll<Result<usize>> {
        file_system::ready(|| {
            if self.has_failed() {
                return Ok(buffer.len());
            }
            self.state.with(|state| {
                let (start, end) = (state.area.get_point_1(), state.area.get_point_2());
                let pixels =
                    usize::from(state.area.get_width()) * usize::from(state.area.get_height());
                let data = buffer
                    .get(..pixels * BYTES_PER_PIXEL)
                    .ok_or(Kind::InvalidArgument)?;
                // `check_area` keeps the corners inside the screen, so they
                // are non-negative.
                let result = state.display.set_pixels_raw(
                    start.get_x() as u16,
                    start.get_y() as u16,
                    end.get_x() as u16,
                    end.get_y() as u16,
                    data,
                );
                if let Err(error) = result {
                    self.fail(error);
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
    ) -> Poll<Result<()>> {
        file_system::ready(|| match command {
            SET_DRAWING_AREA::IDENTIFIER => {
                let area = *SET_DRAWING_AREA::cast_input(input)?;
                check_area(&area, &self.resolution)?;
                self.state.with(|state| {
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

impl<DisplayInterface, PanelModel, ResetPin> MountOperations
    for MipidsiScreenDevice<DisplayInterface, PanelModel, ResetPin>
where
    DisplayInterface: Interface<Word = u8> + Send,
    PanelModel: Model + Send,
    PanelModel::ColorFormat: InterfacePixelFormat<u8>,
    ResetPin: OutputPin + Send,
{
}

impl<DisplayInterface, PanelModel, ResetPin> DirectCharacterDevice
    for MipidsiScreenDevice<DisplayInterface, PanelModel, ResetPin>
where
    DisplayInterface: Interface<Word = u8> + Send,
    PanelModel: Model + Send,
    PanelModel::ColorFormat: InterfacePixelFormat<u8>,
    ResetPin: OutputPin + Send,
{
}
