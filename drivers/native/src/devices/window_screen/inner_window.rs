use alloc::{sync::Arc, vec::Vec};

use device::screen::{Area, Point};
use drivers_shared::devices::screen::check_area;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, rwlock::RwLock};
use graphics::color::{ColorRGBA8888, RenderingColor};
use pixels::Pixels;
use winit::{dpi::PhysicalSize, window};

struct Inner {
    window: Arc<window::Window>,
    pixels: Pixels<'static>,
    framebuffer_size: Point,
    drawing_area: Area,
    was_resized: bool,
}

pub struct InnerWindow(RwLock<CriticalSectionRawMutex, Option<Inner>>);

impl Default for InnerWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl InnerWindow {
    pub const fn new() -> Self {
        Self(RwLock::new(None))
    }

    pub async fn was_resized(&self) -> Result<bool, String> {
        let mut inner = self.0.write().await;

        let inner = inner
            .as_mut()
            .ok_or_else(|| "Window is None.".to_string())?;

        let was_resized = inner.was_resized;

        inner.was_resized = false;

        Ok(was_resized)
    }

    /// Sets the size of the frame, in Xila pixels, and of the window surface.
    pub async fn resize(&self, new_size: Point, surface: PhysicalSize<u32>) -> Result<(), String> {
        let mut inner = self.0.write().await;

        let inner = inner
            .as_mut()
            .ok_or_else(|| "Window is None.".to_string())?;

        inner
            .pixels
            .resize_buffer(new_size.get_x() as u32, new_size.get_y() as u32)
            .map_err(|error| format!("Pixels buffer resize error: {error:?}"))?;

        inner
            .pixels
            .resize_surface(surface.width, surface.height)
            .map_err(|error| format!("Pixels resize error: {error:?}"))?;

        inner.was_resized = true;
        inner.framebuffer_size = new_size;

        Ok(())
    }

    pub async fn replace(
        &self,
        window: Arc<window::Window>,
        pixels: Pixels<'static>,
        framebuffer_size: Point,
    ) {
        let new_inner = Inner {
            window,
            pixels,
            framebuffer_size,
            drawing_area: Area::default(),
            was_resized: true,
        };

        self.0.write().await.replace(new_inner);
    }

    pub async fn get_resolution(&self) -> Option<Point> {
        let inner = self.0.read().await;

        inner.as_ref().map(|inner| inner.framebuffer_size)
    }

    pub async fn snapshot_rgba(&self) -> Result<FramebufferSnapshot, String> {
        let inner = self.0.read().await;
        let inner = inner
            .as_ref()
            .ok_or_else(|| "Window is None.".to_string())?;
        let width = inner.framebuffer_size.get_x() as u32;
        let height = inner.framebuffer_size.get_y() as u32;
        let pixels = inner.pixels.frame();
        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|count| count.checked_mul(4))
            .ok_or_else(|| "Framebuffer dimensions overflow.".to_string())?;

        if pixels.len() != expected_len {
            return Err("Framebuffer dimensions do not match pixel storage.".to_string());
        }

        Ok(FramebufferSnapshot {
            width,
            height,
            rgba: convert_frame_to_rgba(pixels)?,
        })
    }

    pub async fn render(&self) -> Result<(), String> {
        let mut inner = self.0.write().await;

        let Inner { pixels, window, .. } = inner
            .as_mut()
            .ok_or_else(|| "Window is None.".to_string())?;

        pixels
            .render()
            .map_err(|error| format!("Pixels render error: {error:?}"))?;

        window.request_redraw();

        Ok(())
    }

    pub async fn set_drawing_area(&self, area: Area) -> io_error::Result<()> {
        let mut inner = self.0.write().await;

        let inner = inner.as_mut().ok_or(io_error::Kind::InputOutput)?;

        update_drawing_area(&mut inner.drawing_area, area, &inner.framebuffer_size)
    }

    pub async fn draw(&self, data_buffer: &[RenderingColor]) -> Result<(), String> {
        let mut inner = self.0.write().await;

        let Inner {
            pixels,
            framebuffer_size,
            drawing_area,
            ..
        } = inner
            .as_mut()
            .ok_or_else(|| "Window is None.".to_string())?;

        let frame_width = framebuffer_size.get_x() as usize;

        let point_1 = drawing_area.get_point_1();
        let point_2 = drawing_area.get_point_2();

        let frame = pixels.frame_mut();
        let frame = unsafe {
            core::slice::from_raw_parts_mut(
                frame.as_mut_ptr() as *mut ColorRGBA8888,
                frame.len() / size_of::<ColorRGBA8888>(),
            )
        };

        let frame_x_start = point_1.get_x() as usize;
        let frame_y_start = point_1.get_y() as usize;
        let width = (point_2.get_x() - point_1.get_x() + 1) as usize;
        let height = (point_2.get_y() - point_1.get_y() + 1) as usize;

        for (y, data_row) in data_buffer.chunks(width).enumerate().take(height) {
            let frame_row_start = (frame_y_start + y) * frame_width + frame_x_start;
            let frame_row_start = usize::min(frame_row_start, frame.len());
            let frame_row_end = usize::min(frame_row_start + width, frame.len());
            let frame_row = &mut frame[frame_row_start..frame_row_end];

            frame_row
                .iter_mut()
                .zip(data_row.iter())
                .for_each(|(destination, &source)| {
                    *destination = source.into();
                });
        }

        Ok(())
    }
}

fn update_drawing_area(current: &mut Area, area: Area, resolution: &Point) -> io_error::Result<()> {
    check_area(&area, resolution)?;
    *current = area;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FramebufferSnapshot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn convert_frame_to_rgba(frame: &[u8]) -> Result<Vec<u8>, String> {
    if !frame.len().is_multiple_of(4) {
        return Err("Framebuffer has an incomplete pixel.".to_string());
    }

    let mut rgba = Vec::with_capacity(frame.len());
    let (pixels, _) = frame.as_chunks::<4>();
    for bytes in pixels {
        let color = ColorRGBA8888::from(u32::from_ne_bytes(*bytes));
        rgba.extend_from_slice(&[
            color.get_red(),
            color.get_green(),
            color.get_blue(),
            color.get_alpha(),
        ]);
    }
    Ok(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing_area_update_rejects_invalid_coordinates() {
        let resolution = Point::new(8, 6);
        let valid = Area::new(Point::new(0, 0), Point::new(7, 5));
        let mut current = Area::default();
        assert_eq!(
            update_drawing_area(&mut current, valid, &resolution),
            Ok(())
        );

        for area in [
            Area::new(Point::new(3, 0), Point::new(2, 1)),
            Area::new(Point::new(0, 0), Point::new(8, 5)),
        ] {
            assert_eq!(
                update_drawing_area(&mut current, area, &resolution),
                Err(io_error::Kind::InvalidArgument),
            );
            assert_eq!(current, valid);
        }
    }

    #[test]
    fn rgba_conversion_preserves_channel_order() {
        let color = ColorRGBA8888::new(0x12, 0x34, 0x56, 0x78);
        let input = color.as_u32().to_ne_bytes();
        assert_eq!(
            convert_frame_to_rgba(&input).unwrap(),
            [0x12, 0x34, 0x56, 0x78]
        );
    }

    #[test]
    fn rgba_conversion_rejects_partial_pixel() {
        assert!(convert_frame_to_rgba(&[1, 2, 3]).is_err());
    }
}
