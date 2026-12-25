use std::time::Duration;

#[cfg(target_os = "macos")]
use winit::platform::macos::EventLoopBuilderExtMacOS;
use winit::platform::pump_events::EventLoopExtPumpEvents;
#[cfg(target_os = "linux")]
use winit::platform::wayland::EventLoopBuilderExtWayland;
#[cfg(windows)]
use winit::platform::windows::EventLoopBuilderExtWindows;

use crate::window_screen::window::Window;

/// How long one run waits for a window event.
///
/// On Linux, each frame requests the next one, so there is always an event. The
/// other systems send no event for a hidden or minimized window. The wait would
/// then stop all of Xila, because this thread also runs its tasks.
const EVENT_TIMEOUT: Option<Duration> = if cfg!(target_os = "linux") {
    None
} else {
    Some(Duration::ZERO)
};

pub struct Runner<'a>(Window<'a>, winit::event_loop::EventLoop<()>);

impl<'a> Runner<'a> {
    /// On macOS, call this function on the main thread.
    pub fn new(window: Window<'a>) -> Self {
        let mut builder = winit::event_loop::EventLoop::builder();
        // The default menu ends the process at once on Command+Q. Without it,
        // the window gets the key and Xila stops in the correct order.
        #[cfg(target_os = "macos")]
        builder.with_default_menu(false);
        #[cfg(not(target_os = "macos"))]
        builder.with_any_thread(true);
        let event_loop = builder.build().unwrap();

        let mut event_loop = Self(window, event_loop);

        event_loop.run_once();

        event_loop
    }

    pub fn run_once(&mut self) {
        self.1.pump_app_events(EVENT_TIMEOUT, &mut self.0);
    }

    /// Runs the window. Calls `close` when the user closes it: the window stays
    /// until the process ends, so that Xila can stop its tasks first.
    pub async fn run(&mut self, close: impl Fn()) {
        loop {
            self.run_once();
            if self.0.take_close_request() {
                close();
            }
            task::Manager::sleep(Duration::from_millis(16)).await;
        }
    }
}
