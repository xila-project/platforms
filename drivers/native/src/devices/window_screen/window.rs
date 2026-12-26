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
    keyboard::{self, NamedKey},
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

/// Returns the Xila events of a key of the window.
///
/// A key with a text gives a press and a release at once. Xila has no code for
/// some keys, for example Shift, and these give no event: an event for a held
/// Shift key would make Xila ignore the character that comes with it.
fn key_events(
    text: Option<&str>,
    key: &keyboard::Key,
    state: ElementState,
) -> [Option<(Key, State)>; 2] {
    if let Some(text) = text {
        if state == ElementState::Released {
            return [None; 2];
        }
        let key = match text.as_bytes()[0] {
            b'\n' | b'\r' => Key::Enter,
            character => Key::Character(character),
        };
        return [Some((key, State::Pressed)), Some((key, State::Released))];
    }
    let keyboard::Key::Named(key) = key else {
        return [None; 2];
    };
    let key = match key {
        NamedKey::ArrowUp => Key::Up,
        NamedKey::ArrowDown => Key::Down,
        NamedKey::ArrowLeft => Key::Left,
        NamedKey::ArrowRight => Key::Right,
        NamedKey::Escape => Key::Escape,
        NamedKey::Delete => Key::Delete,
        NamedKey::Backspace => Key::Backspace,
        NamedKey::Enter => Key::Enter,
        NamedKey::PageDown | NamedKey::NavigateNext => Key::Next,
        NamedKey::PageUp | NamedKey::NavigatePrevious => Key::Previous,
        NamedKey::Home => Key::Home,
        NamedKey::End => Key::End,
        _ => return [None; 2],
    };
    let state = match state {
        ElementState::Pressed => State::Pressed,
        ElementState::Released => State::Released,
    };
    [Some((key, state)), None]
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
                let events = key_events(event.text.as_deref(), &event.logical_key, event.state);
                if self.is_control_pressed
                    && let [Some((Key::Character(b'v' | b'V'), _)), _] = events
                {
                    self.paste();
                    return;
                }
                for event in events.into_iter().flatten() {
                    if !send_input_event(&self.keyboard_receiver, event) {
                        break;
                    }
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

#[cfg(test)]
mod tests {
    #[cfg(feature = "pointer_wheel")]
    use winit::dpi::PhysicalPosition;

    use super::*;

    #[test]
    fn keys_without_a_code_give_no_event() {
        use ElementState::{Pressed, Released};
        use keyboard::Key::{Character, Dead, Named};

        let events = |text, key, state| key_events(text, &key, state);
        for state in [Pressed, Released] {
            assert_eq!(events(None, Named(NamedKey::Shift), state), [None; 2]);
            assert_eq!(events(None, Dead(Some('^')), state), [None; 2]);
        }
        let character = Key::Character(b'A');
        assert_eq!(
            events(Some("A"), Character("A".into()), Pressed),
            [
                Some((character, State::Pressed)),
                Some((character, State::Released))
            ]
        );
        assert_eq!(
            events(Some("A"), Character("A".into()), Released),
            [None; 2]
        );
        // An arrow key gives the same events with and without Shift.
        assert_eq!(
            events(None, Named(NamedKey::ArrowLeft), Pressed),
            [Some((Key::Left, State::Pressed)), None]
        );
        assert_eq!(
            events(None, Named(NamedKey::ArrowLeft), Released),
            [Some((Key::Left, State::Released)), None]
        );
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
