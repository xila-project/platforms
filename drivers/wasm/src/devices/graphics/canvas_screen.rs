use core::{
    cell::{Cell, RefCell, RefMut},
    slice,
};

use alloc::{boxed::Box, rc::Rc, string::String, vec::Vec};
use device::screen::{Area, GET_DENSITY, GET_RESOLUTION, Point, SET_DRAWING_AREA, WAS_RESIZED};
use drivers_shared::devices::screen::check_area;
use file_system::{
    ControlCommand, ControlCommandIdentifier, DirectBaseOperations, DirectCharacterDevice,
    MountOperations, Size,
};
use graphics::color::RenderingColor;
use shared::{AnyByLayout, slice::align_slice_to};
use wasm_bindgen::{Clamped, JsCast, JsValue, prelude::Closure};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageData};

use crate::devices::graphics::{get_window_size, has_touch_screen};

/// Target height in rows of a single browser partial-rendering tile.
pub const DRAW_BUFFER_TILE_ROWS: usize = 64;

/// Density that the driver reports for a touch screen, in dots per inch.
///
/// The canvas has the size of the window in CSS pixels. The browser already
/// applies the device pixel ratio, so the density does not include it. At 160
/// dots per inch, one density-independent pixel is one CSS pixel. Without a
/// touch screen the driver reports no density, so that the desktop layout does
/// not change (platforms#720).
const TOUCH_SCREEN_DENSITY: u16 = 160;

/// LVGL keeps the startup allocation when the viewport changes. Reserve at
/// least one row at the widest resolution representable by `Point`.
pub const MINIMUM_DRAW_BUFFER_PIXELS: usize = i16::MAX as usize;

/// Maximum browser draw buffer capacity in pixels (128 Ki pixels, or 512 KiB
/// at 4 bytes per pixel in XRGB8888), bounding both the graphics draw buffer
/// and the canvas conversion buffer regardless of viewport size.
pub const MAXIMUM_DRAW_BUFFER_PIXELS: usize = 128 * 1024;

/// Compute the bounded single-tile draw buffer size in pixels for the browser.
///
/// `CanvasScreenDevice` flushes synchronously via `putImageData`, so LVGL
/// renders in partial mode with a single row-sized tile buffer rather than two
/// full-resolution framebuffers.
pub const fn draw_buffer_pixel_count(resolution: &Point) -> usize {
    let width = if resolution.get_x() > 0 {
        resolution.get_x() as usize
    } else {
        1
    };
    let height = if resolution.get_y() > 0 {
        resolution.get_y() as usize
    } else {
        1
    };
    let rows = if height < DRAW_BUFFER_TILE_ROWS {
        height
    } else {
        DRAW_BUFFER_TILE_ROWS
    };
    let pixels = width.saturating_mul(rows);
    if pixels < MINIMUM_DRAW_BUFFER_PIXELS {
        MINIMUM_DRAW_BUFFER_PIXELS
    } else if pixels > MAXIMUM_DRAW_BUFFER_PIXELS {
        MAXIMUM_DRAW_BUFFER_PIXELS
    } else {
        pixels
    }
}

struct Inner {
    canvas: HtmlCanvasElement,
    context: CanvasRenderingContext2d,
    conversion_buffer: Vec<u8>,
    area: Area,
}

impl Inner {
    fn new(canvas: HtmlCanvasElement) -> Result<Self, String> {
        let options = js_sys::Object::new();
        js_sys::Reflect::set(&options, &"alpha".into(), &JsValue::FALSE).unwrap();

        let context = canvas
            .get_context_with_context_options("2d", &options)
            .unwrap()
            .ok_or("No 2D context found")?
            .dyn_into::<CanvasRenderingContext2d>()
            .map_err(|_| "Failed to cast to CanvasRenderingContext2d")?;

        let canvas_screen = Self {
            canvas,
            context,
            conversion_buffer: Vec::new(),
            area: Area::default(),
        };

        Ok(canvas_screen)
    }

    fn get_resolution(&self) -> Point {
        Point::new(self.canvas.width() as _, self.canvas.height() as _)
    }

    #[target_feature(enable = "simd128")]
    unsafe fn rgba_to_bgra_simd(rgba: &[u8], bgra: &mut [u8]) {
        use core::arch::wasm32::*;

        assert_eq!(rgba.len(), bgra.len());
        assert_eq!(rgba.len() % 4, 0, "pixel data must be RGBA-sized");
        let len = rgba.len();
        let mut i = 0;
        while i + 16 <= len {
            let v = unsafe { v128_load(rgba.as_ptr().add(i) as *const v128) };
            // shuffle mask: swap R and B (0 <-> 2)
            let swapped =
                i8x16_shuffle::<2, 1, 0, 3, 6, 5, 4, 7, 10, 9, 8, 11, 14, 13, 12, 15>(v, v);
            unsafe {
                v128_store(bgra.as_mut_ptr().add(i) as *mut v128, swapped);
            }
            i += 16;
        }

        // XRGB8888 on little-endian WASM stores pixels as B,G,R,X.
        // Canvas ImageData expects R,G,B,A. Swap the remaining complete pixels.
        for (src, dst) in rgba[i..]
            .as_chunks::<4>()
            .0
            .iter()
            .zip(bgra[i..].as_chunks_mut::<4>().0.iter_mut())
        {
            dst.copy_from_slice(&[src[2], src[1], src[0], src[3]]);
        }
    }

    fn draw_buffer(&mut self, buffer: &[RenderingColor]) -> Result<(), String> {
        let width = self.area.get_width();
        let height = self.area.get_height();
        if width == 0 || height == 0 {
            return Ok(());
        }

        let pixel_count = (width as usize)
            .checked_mul(height as usize)
            .ok_or("Drawing area pixel count overflowed")?;
        if buffer.len() < pixel_count {
            return Err(alloc::format!(
                "Drawing buffer too small: received {} pixels for {}x{} area",
                buffer.len(),
                width,
                height
            ));
        }
        let bytes_needed = pixel_count
            .checked_mul(size_of::<RenderingColor>())
            .ok_or("Drawing area byte length overflowed")?;

        if self.conversion_buffer.len() < bytes_needed {
            self.conversion_buffer
                .reserve_exact(bytes_needed - self.conversion_buffer.len());
            self.conversion_buffer.resize(bytes_needed, 0);
        }
        let destination = &mut self.conversion_buffer[..bytes_needed];

        let source = unsafe { slice::from_raw_parts(buffer.as_ptr() as *const u8, bytes_needed) };

        unsafe {
            Self::rgba_to_bgra_simd(source, destination);
        }

        // now conversion_buffer is ready as &[u8]
        let image_data = ImageData::new_with_u8_clamped_array_and_sh(
            Clamped(destination),
            width as _,
            height as _,
        )
        .expect("Failed to create ImageData");

        let (x, y) = self.area.get_point_1().into();
        self.context
            .put_image_data(&image_data, x as _, y as _)
            .unwrap();

        Ok(())
    }
}

pub struct CanvasScreenDevice {
    /// Borrowed only inside one synchronous device operation.
    inner: RefCell<Inner>,
    /// The resize callback has its own cell, so it never needs `inner`.
    was_resized: Rc<Cell<bool>>,
}

// SAFETY: this crate rejects WebAssembly with atomics (see `drive.rs`), so one
// thread, the browser's, runs all device operations and all callbacks.
unsafe impl Sync for CanvasScreenDevice {}
unsafe impl Send for CanvasScreenDevice {}

impl CanvasScreenDevice {
    /// Fails instead of waiting: a nested operation on one thread can never
    /// get the lock that its caller holds.
    fn inner(&self) -> io_error::Result<RefMut<'_, Inner>> {
        self.inner
            .try_borrow_mut()
            .map_err(|_| io_error::Kind::ResourceBusy)
    }

    pub async fn new(canvas: HtmlCanvasElement) -> Result<Self, String> {
        let device = Self {
            inner: RefCell::new(Inner::new(canvas.clone())?),
            was_resized: Rc::new(Cell::new(false)),
        };

        let window = web_sys::window().ok_or("Failed to get window")?;
        let was_resized = device.was_resized.clone();
        let window_clone = window.clone();
        let closure = Closure::wrap(Box::new(move |_: web_sys::Event| {
            if let Some((width, height)) = get_window_size(&window_clone) {
                // Setting either dimension clears the bitmap even when its
                // value is unchanged. LVGL does not redraw for an unchanged
                // resolution, so ignore redundant browser resize events.
                if canvas.width() != width || canvas.height() != height {
                    canvas.set_width(width);
                    canvas.set_height(height);
                    was_resized.set(true);
                }
            } else {
                log::error!("Failed to get window size");
            }
        }) as Box<dyn FnMut(_)>);

        window
            .add_event_listener_with_callback("resize", closure.as_ref().unchecked_ref())
            .unwrap();

        closure.forget(); // Prevent memory corruption by keeping the closure alive

        Ok(device)
    }
}

impl DirectBaseOperations for CanvasScreenDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        _: &mut [u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Err(io_error::Kind::Unsupported))
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &[u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| {
            let buffer: &[RenderingColor] =
                align_slice_to(buffer).ok_or(io_error::Kind::InvalidArgument)?;

            self.inner()?
                .draw_buffer(buffer)
                .map_err(|_| io_error::Kind::InputOutput)?;

            Ok(buffer.len())
        })
    }

    fn control(
        &self,
        _cx: &mut core::task::Context<'_>,
        command: ControlCommandIdentifier,
        input: &AnyByLayout,
        output: &mut AnyByLayout,
    ) -> core::task::Poll<io_error::Result<()>> {
        file_system::ready(|| {
            match command {
                SET_DRAWING_AREA::IDENTIFIER => {
                    let area = SET_DRAWING_AREA::cast_input(input)?;

                    let mut inner = self.inner()?;
                    check_area(area, &inner.get_resolution())?;
                    inner.area = *area;
                }
                GET_RESOLUTION::IDENTIFIER => {
                    let point = GET_RESOLUTION::cast_output(output)?;

                    *point = self.inner()?.get_resolution();
                }
                WAS_RESIZED::IDENTIFIER => {
                    let was_resized = WAS_RESIZED::cast_output(output)?;

                    *was_resized = self.was_resized.take() as u8;
                }
                GET_DENSITY::IDENTIFIER if has_touch_screen().unwrap_or(false) => {
                    *GET_DENSITY::cast_output(output)? = TOUCH_SCREEN_DENSITY;
                }
                // Optional commands, such as brightness control, are
                // reported as unsupported so that Settings can hide them.
                _ => return Err(io_error::Kind::Unsupported),
            }

            Ok(())
        })
    }
}

impl MountOperations for CanvasScreenDevice {}

impl DirectCharacterDevice for CanvasScreenDevice {}

#[cfg(test)]
mod color_conversion_tests {
    use alloc::{vec, vec::Vec};
    use wasm_bindgen_test::wasm_bindgen_test;

    fn scalar_swap(source: &[u8]) -> Vec<u8> {
        let (pixels, _) = source.as_chunks::<4>();
        pixels
            .iter()
            .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], pixel[3]])
            .collect()
    }

    #[wasm_bindgen_test]
    fn simd_matches_scalar_for_short_and_unaligned_rectangles() {
        for pixels in 0..=17 {
            let source: Vec<u8> = (0..pixels * 4)
                .map(|index| (index * 37 + 11) as u8)
                .collect();
            let mut destination = vec![0; source.len()];
            unsafe { super::Inner::rgba_to_bgra_simd(&source, &mut destination) };
            assert_eq!(destination, scalar_swap(&source), "pixels={pixels}");
        }
    }

    #[wasm_bindgen_test]
    fn preserves_green_and_alpha_while_swapping_red_and_blue() {
        let source = [10, 20, 30, 40, 255, 128, 0, 77, 0, 255, 255, 255];
        let mut destination = [0; 12];
        unsafe { super::Inner::rgba_to_bgra_simd(&source, &mut destination) };
        assert_eq!(
            destination,
            [30, 20, 10, 40, 0, 128, 255, 77, 255, 255, 0, 255]
        );
    }

    #[wasm_bindgen_test]
    fn draw_buffer_can_hold_a_full_row_after_viewport_growth() {
        let initial_resolution = device::screen::Point::new(64, 48);
        let wide_resolution = device::screen::Point::new(5120, 1440);
        assert!(
            super::draw_buffer_pixel_count(&initial_resolution) >= wide_resolution.get_x() as usize
        );
    }

    #[wasm_bindgen_test]
    fn draw_buffer_pixel_count_uses_bounded_row_tiles() {
        use super::{
            DRAW_BUFFER_TILE_ROWS, MAXIMUM_DRAW_BUFFER_PIXELS, MINIMUM_DRAW_BUFFER_PIXELS,
            draw_buffer_pixel_count,
        };
        use device::screen::Point;

        assert_eq!(
            draw_buffer_pixel_count(&Point::new(800, 600)),
            800 * DRAW_BUFFER_TILE_ROWS
        );
        assert_eq!(
            draw_buffer_pixel_count(&Point::new(1280, 720)),
            1280 * DRAW_BUFFER_TILE_ROWS
        );
        assert_eq!(
            draw_buffer_pixel_count(&Point::new(1920, 1080)),
            1920 * DRAW_BUFFER_TILE_ROWS
        );
        assert_eq!(
            draw_buffer_pixel_count(&Point::new(2560, 1440)),
            MAXIMUM_DRAW_BUFFER_PIXELS
        );
        assert_eq!(
            draw_buffer_pixel_count(&Point::new(3840, 2160)),
            MAXIMUM_DRAW_BUFFER_PIXELS
        );
        assert_eq!(
            draw_buffer_pixel_count(&Point::new(390, 844)),
            MINIMUM_DRAW_BUFFER_PIXELS
        );
        assert_eq!(draw_buffer_pixel_count(&Point::new(1280, 32)), 1280 * 32);
        assert_eq!(
            draw_buffer_pixel_count(&Point::new(32, 32)),
            MINIMUM_DRAW_BUFFER_PIXELS
        );
        assert_eq!(
            draw_buffer_pixel_count(&Point::new(0, 0)),
            MINIMUM_DRAW_BUFFER_PIXELS
        );
        assert_eq!(
            draw_buffer_pixel_count(&Point::new(-100, -100)),
            MINIMUM_DRAW_BUFFER_PIXELS
        );
    }
}
