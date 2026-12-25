use alloc::sync::Arc;

use arboard::Clipboard;
use device::screen::Point;
#[cfg(feature = "pointer_wheel")]
use drivers_shared::devices::WheelSteps;
use drivers_shared::devices::{SharedPointerQueue, send_input_event};
#[cfg(feature = "pointer_wheel")]
use winit::event::MouseScrollDelta;

use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Sender};
use graphics::input::{Key, State};
use pixels::{Pixels, SurfaceTexture};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalSize},
    event::{ElementState, WindowEvent},
    event_loop::ActiveEventLoop,
    window::{self, WindowId},
};

use super::InnerWindow;

pub struct Window<'a> {
    resolution: Point,
    inner_window: &'a InnerWindow,
    keyboard_receiver: Sender<'static, CriticalSectionRawMutex, (Key, State), 512>,
    pointer: &'static SharedPointerQueue,
    /// Command on macOS, Control on the other systems.
    is_shortcut_pressed: bool,
    close_requested: bool,
    /// Window pixels on one side of an Xila pixel.
    pixel_factor: u32,
    /// The largest `pixel_factor` for which the first window fits its display.
    maximum_pixel_factor: u32,
    #[cfg(feature = "pointer_wheel")]
    wheel: WheelSteps,
    clipboard: Clipboard,
}

/// Selects the window pixels on one side of an Xila pixel.
///
/// Core has text of one size only, so a display with a high density needs larger
/// pixels. The factor is a whole number, because another factor would blur the
/// text. Linux keeps one window pixel for each Xila pixel.
fn pixel_factor(scale_factor: f64, maximum: u32) -> u32 {
    if cfg!(target_os = "linux") {
        1
    } else {
        (scale_factor.round() as u32).clamp(1, maximum)
    }
}

/// Returns the largest factor for which the window uses at most nine tenths of
/// the display. The other tenth is for the title bar and the task bar.
fn maximum_pixel_factor(display: PhysicalSize<u32>, width: u32, height: u32) -> u32 {
    let fit = |display: u32, window: u32| display * 9 / 10 / window;
    fit(display.width, width)
        .min(fit(display.height, height))
        .max(1)
}

impl<'a> Window<'a> {
    pub fn new(
        resolution: Point,
        inner_window: &'a InnerWindow,
        keyboard_receiver: Sender<'static, CriticalSectionRawMutex, (Key, State), 512>,
        pointer: &'static SharedPointerQueue,
    ) -> Self {
        Self {
            resolution,
            inner_window,
            keyboard_receiver,
            pointer,
            is_shortcut_pressed: false,
            close_requested: false,
            pixel_factor: 1,
            maximum_pixel_factor: 1,
            #[cfg(feature = "pointer_wheel")]
            wheel: WheelSteps::default(),
            clipboard: Clipboard::new().expect("Failed to initialize clipboard"),
        }
    }

    pub fn take_close_request(&mut self) -> bool {
        core::mem::take(&mut self.close_requested)
    }

    /// Divides a window size into Xila pixels.
    fn frame_size(&self, size: PhysicalSize<u32>) -> Point {
        Point::new(
            (size.width / self.pixel_factor) as i16,
            (size.height / self.pixel_factor) as i16,
        )
    }

    pub fn paste(&mut self) -> Option<()> {
        if let Ok(text) = self.clipboard.get_text() {
            for character in text.chars() {
                let key = Key::Character(character as u8);

                if !send_input_event(&self.keyboard_receiver, (key, State::Pressed))
                    || !send_input_event(&self.keyboard_receiver, (key, State::Released))
                {
                    return None;
                }
            }

            Some(())
        } else {
            None
        }
    }
}

impl<'a> ApplicationHandler for Window<'a> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let (width, height) = (
            self.resolution.get_x() as u32,
            self.resolution.get_y() as u32,
        );
        let mut attributes = window::Window::default_attributes().with_title("Xila");
        if cfg!(target_os = "linux") {
            attributes = attributes.with_inner_size(LogicalSize::new(width, height));
        } else {
            if let Some(display) = event_loop.primary_monitor() {
                self.maximum_pixel_factor = maximum_pixel_factor(display.size(), width, height);
                self.pixel_factor = pixel_factor(display.scale_factor(), self.maximum_pixel_factor);
            }
            attributes = attributes.with_inner_size(PhysicalSize::new(
                width * self.pixel_factor,
                height * self.pixel_factor,
            ));
        }
        let window = Arc::new(event_loop.create_window(attributes).unwrap());

        // Linux reports the real size with an event. macOS sends no event for
        // the first size, which can be smaller than the size above.
        let surface = if cfg!(target_os = "linux") {
            PhysicalSize::new(width, height)
        } else {
            self.pixel_factor = pixel_factor(window.scale_factor(), self.maximum_pixel_factor);
            window.inner_size()
        };
        self.resolution = self.frame_size(surface);

        let pixels = Pixels::new(
            self.resolution.get_x() as u32,
            self.resolution.get_y() as u32,
            SurfaceTexture::new(surface.width, surface.height, window.clone()),
        )
        .unwrap();

        task::block_on(self.inner_window.replace(window, pixels, self.resolution));
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            // On Linux, only the shutdown command of the shell stops Xila.
            #[cfg(not(target_os = "linux"))]
            WindowEvent::CloseRequested => self.close_requested = true,
            #[cfg(not(target_os = "linux"))]
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                // The new size comes with the next event.
                self.pixel_factor = pixel_factor(scale_factor, self.maximum_pixel_factor);
            }
            WindowEvent::RedrawRequested => {
                task::block_on(self.inner_window.render()).unwrap();
            }
            WindowEvent::Resized(size) => {
                let new_resolution = self.frame_size(size);
                if new_resolution.get_x() == 0 || new_resolution.get_y() == 0 {
                    // Windows reports an empty size for a minimized window.
                    return;
                }

                self.resolution = new_resolution;

                task::block_on(self.inner_window.resize(new_resolution, size)).unwrap();
            }
            WindowEvent::KeyboardInput {
                device_id: _,
                event,
                is_synthetic: _,
            } => {
                if let Some(text) = event.text {
                    if event.state == ElementState::Pressed {
                        let key = text.as_bytes()[0];

                        let key = match key {
                            b'\n' | b'\r' => Key::Enter,
                            _ => Key::Character(key),
                        };

                        #[cfg(target_os = "macos")]
                        if key == Key::Character(b'q') && self.is_shortcut_pressed {
                            self.close_requested = true;
                            return;
                        }

                        if (Key::Character(b'v') == key || Key::Character(b'V') == key)
                            && self.is_shortcut_pressed
                        {
                            self.paste();
                            return;
                        }

                        if send_input_event(&self.keyboard_receiver, (key, State::Pressed)) {
                            send_input_event(&self.keyboard_receiver, (key, State::Released));
                        }
                    }
                } else if let winit::keyboard::Key::Named(key) = event.logical_key {
                    let state = match event.state {
                        ElementState::Pressed => State::Pressed,
                        ElementState::Released => State::Released,
                    };

                    let key = match key {
                        winit::keyboard::NamedKey::ArrowUp => Key::Up,
                        winit::keyboard::NamedKey::ArrowDown => Key::Down,
                        winit::keyboard::NamedKey::ArrowLeft => Key::Left,
                        winit::keyboard::NamedKey::ArrowRight => Key::Right,
                        winit::keyboard::NamedKey::Escape => Key::Escape,
                        winit::keyboard::NamedKey::Delete => Key::Delete,
                        winit::keyboard::NamedKey::Backspace => Key::Backspace,
                        winit::keyboard::NamedKey::Enter => Key::Enter,
                        winit::keyboard::NamedKey::PageDown
                        | winit::keyboard::NamedKey::NavigateNext => Key::Next,
                        winit::keyboard::NamedKey::PageUp
                        | winit::keyboard::NamedKey::NavigatePrevious => Key::Previous,
                        winit::keyboard::NamedKey::Home => Key::Home,
                        winit::keyboard::NamedKey::End => Key::End,
                        // Xila has no code for the other keys, for example Shift.
                        // An event for a held Shift key would make Xila ignore
                        // the character that comes with it.
                        _ => return,
                    };

                    send_input_event(&self.keyboard_receiver, (key, state));
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.is_shortcut_pressed = if cfg!(target_os = "macos") {
                    modifiers.state().super_key()
                } else {
                    modifiers.state().control_key()
                };
            }
            WindowEvent::CursorMoved {
                device_id: _,
                position,
            } => {
                // Moves coalesce in the queue and are never dropped for lock contention.
                let factor = f64::from(self.pixel_factor);
                self.pointer
                    .move_to((position.x / factor) as i16, (position.y / factor) as i16);
            }
            #[cfg(feature = "pointer_wheel")]
            WindowEvent::MouseWheel { delta, .. } => {
                self.pointer.scroll(wheel_steps(&mut self.wheel, delta));
            }
            WindowEvent::MouseInput {
                device_id: _,
                state,
                button: _,
            } => {
                let pressed = matches!(state, ElementState::Pressed);
                self.pointer.set_pressed(pressed);
            }
            _ => {}
        }
    }
}

#[cfg(feature = "pointer_wheel")]
fn wheel_steps(wheel: &mut WheelSteps, delta: MouseScrollDelta) -> i16 {
    // Winit reports positive vertical movement when the content moves down.
    match delta {
        MouseScrollDelta::LineDelta(_, vertical) => wheel.add_steps(f64::from(vertical)),
        MouseScrollDelta::PixelDelta(position) => wheel.add_pixels(position.y),
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "pointer_wheel")]
    use winit::dpi::PhysicalPosition;

    use super::*;

    #[test]
    fn a_dense_display_gets_whole_pixels() {
        let linux = cfg!(target_os = "linux");
        for (scale_factor, expected) in [(1.0, 1), (1.25, 1), (1.5, 2), (2.0, 2), (3.0, 3)] {
            let expected = if linux { 1 } else { expected };
            assert_eq!(pixel_factor(scale_factor, 3), expected, "{scale_factor}");
        }
        assert_eq!(pixel_factor(2.0, 1), 1);
    }

    #[test]
    fn the_first_window_fits_its_display() {
        for (width, height, expected) in [
            (1366, 768, 1),
            (1920, 1080, 1),
            (2560, 1600, 2),
            (3840, 2160, 3),
            (640, 480, 1),
        ] {
            let display = PhysicalSize::new(width, height);
            assert_eq!(maximum_pixel_factor(display, 800, 600), expected);
        }
    }

    #[cfg(feature = "pointer_wheel")]
    #[test]
    fn wheel_uses_vertical_line_and_accumulated_pixel_steps() {
        let mut wheel = WheelSteps::default();

        assert_eq!(
            wheel_steps(&mut wheel, MouseScrollDelta::LineDelta(5.0, 0.0)),
            0
        );
        assert_eq!(
            wheel_steps(&mut wheel, MouseScrollDelta::LineDelta(0.0, 2.0)),
            2
        );
        assert_eq!(
            wheel_steps(&mut wheel, MouseScrollDelta::LineDelta(0.0, -0.5)),
            0
        );
        assert_eq!(
            wheel_steps(&mut wheel, MouseScrollDelta::LineDelta(0.0, -0.5)),
            -1
        );
        assert_eq!(
            wheel_steps(
                &mut wheel,
                MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -20.0))
            ),
            0
        );
        assert_eq!(
            wheel_steps(
                &mut wheel,
                MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -22.0))
            ),
            -1
        );
    }
}
