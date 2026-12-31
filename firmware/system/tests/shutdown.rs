//! The shutdown of a product. This file has one test, because a process stops one time.
#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]

extern crate alloc;
extern crate critical_section;

#[allow(dead_code)]
mod common;

use core::time::Duration;

use common::*;
use peripherals::power::PowerController;
use system::{Device, Service, Session};
use xila::{
    lifecycle::{Action, SYSTEM},
    task,
};

testing_support::instantiate_global_allocator!();

/// Records the last action. A real controller does not return.
struct Recorded;

impl PowerController for Recorded {
    fn capabilities(&self) -> u8 {
        1
    }

    fn power_off(&mut self, status: u8) -> Result<(), xila::io_error::Kind> {
        event(format!("power off with status {status}"));
        Ok(())
    }
}

/// A service that records its end.
fn service(name: &'static str) -> Service {
    Service::task(name, async move |context, task| {
        until_stopped(context.task_manager, task).await;
        event(format!("end of {name}"));
    })
}

#[task::test]
async fn a_shutdown_stops_the_services_and_then_uses_the_power_device() {
    let running = product()
        .devices([Device::power(Recorded)])
        .services([
            service("service"),
            service("system service").during_shutdown(),
        ])
        .sessions([Session::console(SHELL)])
        .start(task::test_manager())
        .await;
    task::Manager::sleep(Duration::from_millis(20)).await;
    SYSTEM.request(Action::PowerOff, 3).unwrap();
    running.wait(|| ()).await;
    running.shut_down(Duration::from_secs(1)).await.unwrap();
    // The system service still runs when the power goes off.
    assert_eq!(
        take_events(),
        ["shell [] as 0", "end of service", "power off with status 3"]
    );
}
