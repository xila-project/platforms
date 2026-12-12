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
    dpi::LogicalSize,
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
    is_control_pressed: bool,
    #[cfg(feature = "pointer_wheel")]
    wheel: WheelSteps,
    clipboard: Clipboard,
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
            is_control_pressed: false,
            #[cfg(feature = "pointer_wheel")]
            wheel: WheelSteps::default(),
            clipboard: Clipboard::new().expect("Failed to initialize clipboard"),
        }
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
        let window = {
            let size = LogicalSize::new(
                self.resolution.get_x() as f64,
                self.resolution.get_y() as f64,
            );

            let window_attributes = window::Window::default_attributes()
                .with_title("Xila")
                .with_inner_size(size);

            let window = event_loop.create_window(window_attributes).unwrap();

            Arc::new(window)
        };

        let pixels = {
            let surface_texture = SurfaceTexture::new(
                self.resolution.get_x() as u32,
                self.resolution.get_y() as u32,
                window.clone(),
            );

            Pixels::new(
                self.resolution.get_x() as u32,
                self.resolution.get_y() as u32,
                surface_texture,
            )
            .unwrap()
        };

        task::block_on(self.inner_window.replace(window, pixels, self.resolution));
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => {
                task::block_on(self.inner_window.render()).unwrap();
            }
            WindowEvent::Resized(size) => {
                let new_resolution = Point::new(size.width as i16, size.height as i16);

                self.resolution = new_resolution;

                task::block_on(self.inner_window.resize(new_resolution)).unwrap();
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

                        if (Key::Character(b'v') == key || Key::Character(b'V') == key)
                            && self.is_control_pressed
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
                        _ => Key::Character(0),
                    };

                    send_input_event(&self.keyboard_receiver, (key, state));
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.is_control_pressed = modifiers.state().control_key();
            }
            WindowEvent::CursorMoved {
                device_id: _,
                position,
            } => {
                // Moves coalesce in the queue and are never dropped for lock contention.
                self.pointer.move_to(position.x as i16, position.y as i16);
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

#[cfg(all(test, feature = "pointer_wheel"))]
mod tests {
    use winit::dpi::PhysicalPosition;

    use super::*;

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
