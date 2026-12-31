//! A product with a screen. This file has one test, because LVGL has one state in a process.
#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]

extern crate alloc;
extern crate critical_section;

mod common;

use common::*;
use system::{Session, Stage, Step};
use xila::{graphics, task};

testing_support::instantiate_global_allocator!();

/// A file with the permissions of a program, but no format that Xila can start.
const BROKEN: &str = "/data/broken";

#[task::test]
async fn the_graphical_session_replaces_an_application_that_cannot_start() {
    let system = product()
        .graphics(async |start| {
            let resolution = device::screen::Point::new(320, 240);
            let screen = drivers_headless::HeadlessScreenDevice::new(resolution).unwrap();
            let manager = graphics::initialize_with_input_devices(
                start.time_manager,
                Box::leak(Box::new(screen)),
                &[],
                graphics::get_minimal_buffer_size(&resolution),
                true,
            )
            .await;
            Some(system::graphics::run(start, manager).await)
        })
        .steps([Step::new(Stage::Devices, "", async |start| {
            write(start, BROKEN, "no program").await;
        })])
        .execute(BROKEN, &[], "root")
        .sessions([Session::graphical(DASHBOARD), Session::console(SHELL)]);
    let mut events = events(system).await;
    events.sort();
    assert_eq!(events, ["dashboard [] as 0", "shell [] as 0"]);
}
