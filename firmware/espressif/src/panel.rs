//! Shared start of a landscape panel, and the ST7796 panel with its FT6336U
//! touch controller of the WT32-SC01 boards.

use crate::{AsynchronousFlush, Display, graphics::TouchInputDevice};
use alloc::{boxed::Box, format, string::String};
use core::fmt::Debug;
use device::screen::{Area, Point};
use drivers_shared::devices::{
    display::{LentPixels, MipidsiScreenDevice},
    touch::{FT6336_ADDRESS, Ft6336, TouchTransform},
};
use embedded_hal::digital::OutputPin;
use esp_hal::{
    Blocking,
    delay::Delay,
    gpio::{
        Output,
        interconnect::{PeripheralInput, PeripheralOutput},
    },
    i2c::master::{BusTimeout, Config as I2cConfiguration, I2c, SoftwareTimeout},
    peripherals::I2C0,
    time::{Duration, Rate},
};
use mipidsi::{
    Builder,
    interface::{Interface, InterfacePixelFormat, NonBlockingInterface},
    models::{Model, ST7796},
    options::{ColorInversion, ColorOrder, Orientation, Rotation},
};
use xila::file_system::DirectCharacterDevice;

pub const WIDTH: u16 = 480;
pub const HEIGHT: u16 = 320;
/// The density of the 3.5 inch panel in dots per inch.
const DENSITY: u16 = 165;

const TOUCH_START_MILLISECONDS: u32 = 200;
// Bound a stalled I²C transaction so touch polling cannot hang the graphics loop.
const TOUCH_TRANSACTION_MILLISECONDS: u64 = 5;
type Touch = TouchInputDevice<Ft6336<I2c<'static, Blocking>>>;

/// The geometry of a panel in landscape orientation.
pub struct Landscape {
    /// At most [`WIDTH`] pixels: a wider panel does not start.
    pub width: u16,
    pub height: u16,
    /// Dots per inch.
    pub density: u16,
    /// Rows of one draw buffer.
    pub draw_buffer_rows: usize,
}

/// Four-byte-aligned row buffer so clearing the panel at boot can use DMA
/// directly on controllers that require word-aligned addresses.
#[repr(C, align(4))]
struct AlignedBlackRow([u8; WIDTH as usize * 2]);

impl<PanelInterface, PanelModel, Reset> AsynchronousFlush
    for MipidsiScreenDevice<PanelInterface, PanelModel, Reset>
where
    PanelInterface: NonBlockingInterface<Word = u8, Buffer = LentPixels> + Send,
    PanelInterface::Error: Debug,
    PanelModel: Model + Send,
    PanelModel::ColorFormat: InterfacePixelFormat<u8>,
    Reset: OutputPin + Send,
{
    unsafe fn start_flush(&self, area: Area, data: &[u8]) -> bool {
        // SAFETY: `AsynchronousFlush::start_flush` carries the same lifetime contract
        // as `MipidsiScreenDevice::start_flush`.
        unsafe { MipidsiScreenDevice::start_flush(self, area, data) }
    }

    fn wait_for_flush(&self) {
        MipidsiScreenDevice::wait_for_flush(self);
    }
}

/// Initialises the panel of `builder` and clears it.
fn start_panel<PanelInterface, PanelModel, Reset>(
    builder: Builder<PanelInterface, PanelModel, Reset>,
    landscape: &Landscape,
) -> Result<&'static MipidsiScreenDevice<PanelInterface, PanelModel, Reset>, String>
where
    PanelInterface: Interface<Word = u8> + 'static,
    PanelInterface::Error: Debug,
    PanelModel: Model + 'static,
    PanelModel::ColorFormat: InterfacePixelFormat<u8>,
    Reset: OutputPin + 'static,
{
    let &Landscape { width, height, .. } = landscape;
    if width > WIDTH {
        return Err(format!("the panel has more than {WIDTH} columns"));
    }
    let mut display = builder
        .display_size(height, width)
        .init(&mut Delay::new())
        .map_err(|error| format!("cannot initialise the panel: {error:?}"))?;

    let black_row = AlignedBlackRow([0u8; WIDTH as usize * 2]);
    for row in 0..height {
        display
            .set_pixels_raw(0, row, width - 1, row, &black_row.0[..width as usize * 2])
            .map_err(|error| format!("cannot clear the panel: {error:?}"))?;
    }
    Ok(Box::leak(Box::new(
        MipidsiScreenDevice::new(display, Point::new(width as i16, height as i16))
            .with_density(landscape.density),
    )))
}

/// The display of a started panel, with one draw buffer and blocking flushes.
fn describe(
    screen: &'static dyn DirectCharacterDevice,
    pointer: &'static dyn DirectCharacterDevice,
    landscape: &Landscape,
) -> Display {
    Display {
        screen,
        pointer: Some(pointer),
        draw_buffer_pixels: landscape.width as usize * landscape.draw_buffer_rows,
        double_buffered: false,
        byte_swapped_rgb565: true,
        internal_draw_buffers: true,
        asynchronous_flush: None,
        refresh_period_milliseconds: None,
        align_area_width_even: false,
        light_rendering: false,
    }
}

/// Adds a second draw buffer and flushes that overlap rendering with the
/// transfers of the panel bus.
fn flush_asynchronously(
    display: &mut Display,
    screen: &'static dyn AsynchronousFlush,
    refresh_period_milliseconds: u32,
) {
    display.double_buffered = true;
    display.asynchronous_flush = Some(screen);
    display.refresh_period_milliseconds = Some(refresh_period_milliseconds);
    display.align_area_width_even = true;
}

/// Starts the panel of `builder`, which holds its orientation and its colour
/// settings, with double-buffered flushes that overlap rendering with the
/// transfers of its interface. The board gives its own `pointer`.
pub fn start_landscape<PanelInterface, PanelModel, Reset>(
    builder: Builder<PanelInterface, PanelModel, Reset>,
    landscape: &Landscape,
    pointer: &'static dyn DirectCharacterDevice,
    refresh_period_milliseconds: u32,
) -> Result<Display, String>
where
    PanelInterface: NonBlockingInterface<Word = u8, Buffer = LentPixels> + Send + 'static,
    PanelInterface::Error: Debug,
    PanelModel: Model + Send + 'static,
    PanelModel::ColorFormat: InterfacePixelFormat<u8>,
    Reset: OutputPin + Send + 'static,
{
    let screen = start_panel(builder, landscape)?;
    let mut display = describe(screen, pointer, landscape);
    flush_asynchronously(&mut display, screen, refresh_period_milliseconds);
    Ok(display)
}

fn initialize_touch(
    i2c: I2C0<'static>,
    touch_data: impl PeripheralInput<'static> + PeripheralOutput<'static>,
    touch_clock: impl PeripheralInput<'static> + PeripheralOutput<'static>,
) -> Result<(&'static Touch, (u8, u8)), String> {
    let i2c = I2c::new(
        i2c,
        I2cConfiguration::default()
            .with_frequency(Rate::from_khz(400))
            .with_timeout(BusTimeout::Maximum)
            .with_software_timeout(SoftwareTimeout::Transaction(Duration::from_millis(
                TOUCH_TRANSACTION_MILLISECONDS,
            ))),
    )
    .map_err(|error| format!("cannot configure the touch I²C bus: {error:?}"))?
    .with_sda(touch_data)
    .with_scl(touch_clock);
    let mut controller = Ft6336::new(
        i2c,
        FT6336_ADDRESS,
        TouchTransform {
            width: WIDTH,
            height: HEIGHT,
            swap_axes: true,
            mirror_x: false,
            mirror_y: true,
        },
    );
    Delay::new().delay_millis(TOUCH_START_MILLISECONDS);
    // A reset of the chip does not reset the controller. If the reset interrupts
    // a read, the controller holds the data line low and the first transfer can
    // time out. The I²C driver then clears the bus, so one more attempt is enough.
    let (chip, vendor) = controller
        .identifiers()
        .or_else(|_| controller.identifiers())
        .map_err(|error| {
            format!(
                "the FT6336U touch controller does not answer at {FT6336_ADDRESS:#04x} ({error:?})"
            )
        })?;
    let touch: &'static Touch = Box::leak(Box::new(TouchInputDevice::new(controller)));
    Ok((touch, (chip, vendor)))
}

/// The ST7796 panel of the WT32-SC01 boards behind `interface`.
fn st7796<PanelInterface: Interface<Word = u8>>(
    interface: PanelInterface,
    reset: Output<'static>,
    inversion: ColorInversion,
) -> Builder<PanelInterface, ST7796, Output<'static>> {
    Builder::new(ST7796, interface)
        .reset_pin(reset)
        .orientation(Orientation {
            rotation: Rotation::Deg90,
            mirrored: true,
        })
        .color_order(ColorOrder::Bgr)
        .invert_colors(inversion)
}

const fn wt32_landscape(draw_buffer_rows: usize) -> Landscape {
    Landscape {
        width: WIDTH,
        height: HEIGHT,
        density: DENSITY,
        draw_buffer_rows,
    }
}

/// Starts the panel and probes the polled touch controller for a board with
/// the WT32-SC01 landscape wiring.
pub fn start<PanelInterface>(
    interface: PanelInterface,
    reset: Output<'static>,
    i2c: I2C0<'static>,
    touch_data: impl PeripheralInput<'static> + PeripheralOutput<'static>,
    touch_clock: impl PeripheralInput<'static> + PeripheralOutput<'static>,
    inversion: ColorInversion,
    draw_buffer_rows: usize,
) -> Result<(Display, (u8, u8)), String>
where
    PanelInterface: Interface<Word = u8> + Send + 'static,
    PanelInterface::Error: Debug,
{
    let landscape = wt32_landscape(draw_buffer_rows);
    let screen = start_panel(st7796(interface, reset, inversion), &landscape)?;
    let (touch, identifiers) = initialize_touch(i2c, touch_data, touch_clock)?;
    Ok((describe(screen, touch, &landscape), identifiers))
}

/// Starts the panel with double-buffered flushes that overlap rendering with
/// the transfers of `interface`, and probes the polled touch controller for a
/// board with the WT32-SC01 landscape wiring.
#[expect(clippy::too_many_arguments)]
pub fn start_asynchronous<PanelInterface>(
    interface: PanelInterface,
    reset: Output<'static>,
    i2c: I2C0<'static>,
    touch_data: impl PeripheralInput<'static> + PeripheralOutput<'static>,
    touch_clock: impl PeripheralInput<'static> + PeripheralOutput<'static>,
    inversion: ColorInversion,
    draw_buffer_rows: usize,
    refresh_period_milliseconds: u32,
) -> Result<(Display, (u8, u8)), String>
where
    PanelInterface: NonBlockingInterface<Word = u8, Buffer = LentPixels> + Send + 'static,
    PanelInterface::Error: Debug,
{
    let landscape = wt32_landscape(draw_buffer_rows);
    let screen = start_panel(st7796(interface, reset, inversion), &landscape)?;
    let (touch, identifiers) = initialize_touch(i2c, touch_data, touch_clock)?;
    let mut display = describe(screen, touch, &landscape);
    flush_asynchronously(&mut display, screen, refresh_period_milliseconds);
    Ok((display, identifiers))
}
