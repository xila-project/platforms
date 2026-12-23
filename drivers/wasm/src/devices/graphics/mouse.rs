use alloc::{boxed::Box, format, string::String};
use device::screen::Point;
use drivers_shared::devices::SharedPointerQueue;
#[cfg(feature = "pointer_wheel")]
use drivers_shared::devices::WheelSteps;
use file_system::{DirectBaseOperations, DirectCharacterDevice, MountOperations, Size};
use graphics::input::{InputData, State};
use portable_atomic_util::Arc;
use wasm_bindgen::{JsCast, prelude::Closure};
#[cfg(feature = "pointer_wheel")]
use web_sys::WheelEvent;
use web_sys::{HtmlCanvasElement, MouseEvent, PointerEvent, TouchEvent};

/// Pointer events queue up between LVGL reads, so a press and its release that arrive within one
/// frame both reach LVGL.
pub struct MouseDevice(Arc<SharedPointerQueue>);

fn clamp_coordinate(value: i32) -> i16 {
    value.clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

impl MouseDevice {
    pub fn new(canvas: &HtmlCanvasElement) -> Result<Self, String> {
        let queue = Arc::new(SharedPointerQueue::new());

        let queue_clone = queue.clone();
        let closure = Closure::wrap(Box::new(move |event: MouseEvent| {
            // The window also reports the clicks on the other parts of the page.
            if event.type_() == "mouseup" && !queue_clone.latest().pressed {
                return;
            }
            queue_clone.update(
                clamp_coordinate(event.client_x()),
                clamp_coordinate(event.client_y()),
                event.buttons() != 0,
            );
        }) as Box<dyn FnMut(MouseEvent)>);

        for event in ["mousedown", "mousemove", "mouseleave"] {
            canvas
                .add_event_listener_with_callback(event, closure.as_ref().unchecked_ref())
                .map_err(|_| format!("Failed to add {event} event listener"))?;
        }
        // The release is listened for on the window: a button released after the pointer left the
        // canvas is never delivered to the canvas and would leave the press stuck.
        web_sys::window()
            .ok_or("No window available")?
            .add_event_listener_with_callback("mouseup", closure.as_ref().unchecked_ref())
            .map_err(|_| "Failed to add mouseup event listener")?;
        closure.forget(); // Prevent memory leak by keeping the closure alive

        // The canvas captures a pressed mouse, so a drag continues when the pointer leaves the
        // canvas. The browser ends the capture with the release. A finger is always captured.
        let capture_canvas = canvas.clone();
        let capture_closure = Closure::wrap(Box::new(move |event: PointerEvent| {
            // An error means that the button is already released.
            let _ = capture_canvas.set_pointer_capture(event.pointer_id());
        }) as Box<dyn FnMut(PointerEvent)>);
        canvas
            .add_event_listener_with_callback(
                "pointerdown",
                capture_closure.as_ref().unchecked_ref(),
            )
            .map_err(|_| "Failed to add pointerdown event listener")?;
        capture_closure.forget();

        #[cfg(feature = "pointer_wheel")]
        {
            let queue = queue.clone();
            let mut wheel = WheelSteps::default();
            let wheel_closure = Closure::wrap(Box::new(move |event: WheelEvent| {
                if event.ctrl_key() {
                    return;
                }
                let mode = event.delta_mode();
                let vertical = -event.delta_y();
                if !vertical.is_finite() {
                    return;
                }
                let steps = match mode {
                    WheelEvent::DOM_DELTA_PIXEL => {
                        let limit = WheelSteps::PIXELS_PER_STEP;
                        wheel.add_pixels(vertical.clamp(-limit, limit))
                    }
                    WheelEvent::DOM_DELTA_LINE | WheelEvent::DOM_DELTA_PAGE => {
                        wheel.add_steps(vertical.clamp(-1.0, 1.0))
                    }
                    _ => return,
                };
                // A remainder just below one step can round the sum up to two steps.
                let steps = steps.clamp(-1, 1);
                event.prevent_default();
                if steps != 0 {
                    queue.scroll_at(
                        clamp_coordinate(event.client_x()),
                        clamp_coordinate(event.client_y()),
                        event.buttons() != 0,
                        steps,
                    );
                }
            }) as Box<dyn FnMut(WheelEvent)>);
            canvas
                .add_event_listener_with_callback("wheel", wheel_closure.as_ref().unchecked_ref())
                .map_err(|_| "Failed to add wheel event listener")?;
            wheel_closure.forget();
        }

        // Add touch event support. Only the first finger drives the pointer: other fingers are
        // ignored, and lifting one of them must not release the pointer.
        let queue_clone = queue.clone();
        let mut primary_touch: Option<i32> = None;
        let touch_closure = Closure::wrap(Box::new(move |event: TouchEvent| {
            event.prevent_default(); // Prevent default touch behavior

            let find = |list: web_sys::TouchList, identifier: i32| {
                (0..list.length())
                    .filter_map(|index| list.get(index))
                    .find(|touch| touch.identifier() == identifier)
            };
            let position = |touch: &web_sys::Touch| {
                (
                    clamp_coordinate(touch.client_x()),
                    clamp_coordinate(touch.client_y()),
                )
            };

            match event.type_().as_str() {
                "touchstart" => {
                    // The browser can lose the end of a touch, for example when it shows a dialog.
                    // Release the lost finger, or no other finger can press again.
                    if primary_touch.is_some_and(|id| find(event.touches(), id).is_none()) {
                        primary_touch = None;
                        let latest = queue_clone.latest();
                        queue_clone.update(latest.x, latest.y, false);
                    }
                    if primary_touch.is_none()
                        && let Some(touch) = event.changed_touches().get(0)
                    {
                        primary_touch = Some(touch.identifier());
                        let (x, y) = position(&touch);
                        queue_clone.update(x, y, true);
                    }
                }
                "touchmove" => {
                    if let Some(touch) = primary_touch.and_then(|id| find(event.touches(), id)) {
                        let (x, y) = position(&touch);
                        queue_clone.update(x, y, true);
                    }
                }
                // touchend, touchcancel: release where the primary finger was lifted.
                _ => {
                    if let Some(touch) =
                        primary_touch.and_then(|id| find(event.changed_touches(), id))
                    {
                        let (x, y) = position(&touch);
                        queue_clone.update(x, y, false);
                        primary_touch = None;
                    }
                }
            }
        }) as Box<dyn FnMut(TouchEvent)>);

        for event in ["touchstart", "touchend", "touchmove", "touchcancel"] {
            canvas
                .add_event_listener_with_callback(event, touch_closure.as_ref().unchecked_ref())
                .map_err(|_| format!("Failed to add {event} event listener"))?;
        }
        touch_closure.forget(); // Prevent memory leak by keeping the closure alive

        Ok(Self(queue))
    }
}

impl DirectBaseOperations for MouseDevice {
    fn read(
        &self,
        _cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| {
            let data: &mut InputData = buffer
                .try_into()
                .map_err(|_| io_error::Kind::InvalidArgument)?;

            // One queued sample per read; LVGL reads again while `continue` is set.
            let (sample, more) = self.0.next_sample();
            data.set(
                Point::new(sample.x, sample.y),
                if sample.pressed {
                    State::Pressed
                } else {
                    State::Released
                },
            );
            #[cfg(feature = "pointer_wheel")]
            {
                data.wheel_delta = i16::from(sample.wheel_delta);
            }
            data.set_continue(more);

            Ok(buffer.len())
        })
    }

    fn write(
        &self,
        _cx: &mut core::task::Context<'_>,
        _: &[u8],
        _: Size,
    ) -> core::task::Poll<io_error::Result<usize>> {
        file_system::ready(|| Err(io_error::Kind::Unsupported))
    }
}

impl MountOperations for MouseDevice {}

impl DirectCharacterDevice for MouseDevice {}
