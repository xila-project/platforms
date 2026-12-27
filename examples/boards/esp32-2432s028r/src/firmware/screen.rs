//! The 320 x 240 panel on SPI2 with asynchronous DMA, and the XPT2046 touch
//! controller on SPI3.

use alloc::{boxed::Box, format, string::String};
use core::ptr::addr_of_mut;

use drivers_espressif::spi_display::{
    DESCRIPTOR_CHUNK_SIZE, MAXIMUM_DMA_TRANSFER_SIZE, MINIMUM_DMA_TRANSFER_SIZE, SpiDisplayBus,
};
use drivers_shared::devices::touch::{RawRange, TouchTransform, Xpt2046, Xpt2046Calibration};
use embedded_hal_bus::spi::ExclusiveDevice;
use esp_hal::{
    dma::DmaDescriptor,
    gpio::{Level, Output, OutputConfig, OutputPin},
    ledc::Ledc,
    peripherals::{
        DMA_SPI2, GPIO2, GPIO13, GPIO14, GPIO15, GPIO21, GPIO25, GPIO32, GPIO33, GPIO39, SPI2, SPI3,
    },
    spi::master::{Config as SpiConfiguration, Spi},
    time::Rate,
};
use firmware::{
    Display, backlight,
    graphics::TouchInputDevice,
    panel::{self, Landscape},
};
#[cfg(not(feature = "panel-st7789"))]
use mipidsi::models::ILI9341Rgb565 as Panel;
#[cfg(feature = "panel-st7789")]
use mipidsi::models::ST7789 as Panel;
use mipidsi::{
    Builder,
    options::{ColorOrder, Orientation, Rotation},
};

const LANDSCAPE: Landscape = Landscape {
    width: 320,
    height: 240,
    // 400 pixels on the 2.8 inch diagonal.
    density: 143,
    // Two buffers of 12,800 bytes: the panel takes 12 strips of 20 rows.
    draw_buffer_rows: 20,
};

const DRAW_BUFFER_BYTES: usize = LANDSCAPE.width as usize * LANDSCAPE.draw_buffer_rows * 2;
const DESCRIPTOR_COUNT: usize = DRAW_BUFFER_BYTES.div_ceil(DESCRIPTOR_CHUNK_SIZE);
const _: () = assert!(DRAW_BUFFER_BYTES <= MAXIMUM_DMA_TRANSFER_SIZE);

static mut DESCRIPTORS: [DmaDescriptor; DESCRIPTOR_COUNT] =
    [DmaDescriptor::EMPTY; DESCRIPTOR_COUNT];

/// The 80 MHz clock of the bus divided by two. The write cycle of 25 ns is
/// shorter than the 100 ns of the ILI9341 specification. The Arduino
/// configuration for this board uses 55 MHz.
const DISPLAY_FREQUENCY: Rate = Rate::from_mhz(40);

/// The limit of the XPT2046.
const TOUCH_FREQUENCY: Rate = Rate::from_mhz(2);

/// LVGL display refresh and touch polling period (about 60 Hz).
const REFRESH_PERIOD_MILLISECONDS: u32 = 16;

/// The results of the touch controller at the edges of the screen, from the
/// Arduino examples for this board. Each panel is a little different.
const CALIBRATION: Xpt2046Calibration = Xpt2046Calibration {
    x: RawRange::new(240, 3800),
    y: RawRange::new(200, 3700),
};

pub(super) struct Pins {
    pub spi: SPI2<'static>,
    pub dma: DMA_SPI2<'static>,
    pub data: GPIO13<'static>,
    pub clock: GPIO14<'static>,
    pub select: GPIO15<'static>,
    pub command_data: GPIO2<'static>,
    /// Active high, dimmed by LEDC PWM.
    pub backlight: GPIO21<'static>,
    pub touch_spi: SPI3<'static>,
    pub touch_clock: GPIO25<'static>,
    pub touch_data_in: GPIO32<'static>,
    pub touch_data_out: GPIO39<'static>,
    pub touch_select: GPIO33<'static>,
}

/// An output that starts high, the idle level of a chip select line.
fn high(pin: impl OutputPin + 'static) -> Output<'static> {
    Output::new(pin, Level::High, OutputConfig::default())
}

/// Starts the panel and the touch controller. The board cannot read an answer
/// of the panel, so an error is a wrong configuration, not a missing panel.
pub(super) fn start(pins: Pins, ledc: &Ledc<'static>) -> Result<Display, String> {
    // Dark until the panel holds a black frame.
    let backlight = backlight::start(ledc, pins.backlight)?;
    let touch_spi = Spi::new(
        pins.touch_spi,
        SpiConfiguration::default().with_frequency(TOUCH_FREQUENCY),
    )
    .map_err(|error| format!("cannot configure the touch bus: {error:?}"))?
    .with_sck(pins.touch_clock)
    .with_mosi(pins.touch_data_in)
    .with_miso(pins.touch_data_out);
    let Ok(touch_device) = ExclusiveDevice::new_no_delay(touch_spi, high(pins.touch_select));
    // The X axis of the controller is the short side of the panel.
    let transform = TouchTransform {
        width: LANDSCAPE.width,
        height: LANDSCAPE.height,
        swap_axes: true,
        mirror_x: false,
        mirror_y: false,
    };
    let touch = Box::leak(Box::new(TouchInputDevice::new(Xpt2046::new(
        touch_device,
        CALIBRATION,
        transform,
    ))));

    let spi = Spi::new(
        pins.spi,
        SpiConfiguration::default()
            .with_frequency(DISPLAY_FREQUENCY)
            .with_min_async_transfer_size(MINIMUM_DMA_TRANSFER_SIZE),
    )
    .map_err(|error| format!("cannot configure the display bus: {error:?}"))?
    .with_mosi(pins.data)
    .with_sck(pins.clock)
    .with_dma(pins.dma);
    // SAFETY: `start` runs once at boot and is the only user of `DESCRIPTORS`.
    let descriptors = unsafe { &mut *addr_of_mut!(DESCRIPTORS) };
    let bus = SpiDisplayBus::new(spi, high(pins.select), high(pins.command_data), descriptors)
        .map_err(|error| format!("cannot use the display bus: {error:?}"))?;

    // The reset line of the panel is the reset line of the ESP32. The two
    // panels have opposite column orders.
    let builder = Builder::new(Panel, bus)
        .orientation(Orientation {
            rotation: Rotation::Deg90,
            mirrored: cfg!(not(feature = "panel-st7789")),
        })
        .color_order(ColorOrder::Bgr);
    let mut display =
        panel::start_landscape(builder, &LANDSCAPE, touch, REFRESH_PERIOD_MILLISECONDS)?;
    // A whole frame takes at least 31 ms on the bus. Without PSRAM, the
    // buffers that animations and blended backdrops need are expensive too.
    display.light_rendering = true;
    // Full brightness until the saved appearance sets the user's level.
    backlight::attach(&mut display, backlight)?;
    Ok(display)
}
