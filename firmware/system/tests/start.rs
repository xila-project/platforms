//! The start of small products.
#![cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]

extern crate alloc;
extern crate critical_section;

mod common;

use common::*;
use startup_application::CONFIGURATION_PATH;
use system::{Clients, Device, Network, Program, Service, Session, Stage, Start, Step, System};
use xila::task;

testing_support::instantiate_global_allocator!();

#[task::test]
async fn the_order_of_the_declaration_has_no_effect() {
    let service = |name: &'static str| {
        Service::new(name, move |_, _| async move {
            event(name);
            Ok(())
        })
    };
    let system = product()
        .sessions([Session::console(SHELL)])
        .services([
            service("service"),
            service("network service").needs_network(),
            service("system service").during_shutdown(),
        ])
        .steps([Step::new(Stage::Services, "", async |_| event("services"))])
        .steps([Step::new(Stage::Programs, "", async |_| event("programs"))])
        .steps([Step::new(Stage::Accounts, "", async |_| event("accounts"))])
        .steps([Step::new(Stage::Graphics, "", async |_| event("graphics"))])
        .steps([Step::new(Stage::Devices, "", async |_| event("devices"))]);
    assert_eq!(
        events(system).await,
        [
            "devices",
            "accounts",
            "graphics",
            "programs",
            "system service",
            "service",
            "services",
            "shell [] as 0"
        ]
    );
}

#[task::test]
async fn a_program_runs_without_a_session_and_with_its_arguments() {
    let system = product()
        .accounts()
        .execute(DASHBOARD, &["--full-screen"], "root");
    assert_eq!(
        events(system).await,
        [r#"dashboard ["--full-screen"] as 0"#]
    );
}

#[task::test]
async fn a_program_does_not_replace_the_console() {
    let system = product()
        .execute(DASHBOARD, &[], "root")
        .sessions([Session::console(SHELL)]);
    let mut events = events(system).await;
    events.sort();
    assert_eq!(events, ["dashboard [] as 0", "shell [] as 0"]);
}

#[task::test]
async fn the_file_of_the_owner_wins() {
    let system = product()
        .execute(DASHBOARD, &[], "root")
        .startup_file()
        .steps([Step::new(Stage::Devices, "", async |start| {
            let content = format!(r#"{{"command": "{SHELL}", "user": "root"}}"#);
            write(start, CONFIGURATION_PATH, &content).await;
        })]);
    assert_eq!(events(system).await, ["shell [] as 0"]);
}

#[task::test]
async fn a_program_that_cannot_start_does_not_stop_the_product() {
    let system = product()
        .execute("/system/executables/missing", &[], "root")
        .execute(DASHBOARD, &[], "nobody")
        .sessions([Session::graphical(DASHBOARD), Session::console(SHELL)]);
    // Without a screen, the graphical session does not start either.
    assert_eq!(events(system).await, ["shell [] as 0"]);
}

#[task::test]
async fn a_part_that_fails_does_not_stop_the_other_parts() {
    let null = &drivers_core::NullDevice;
    let system = product()
        .devices([
            Device::new("/devices/time/clock", null),
            Device::optional("/devices/absent", || Err("not connected".into())),
            Device::optional("/devices/present", || Ok(null)),
        ])
        .accounts()
        .programs([Program::device("/devices/present/program", null)])
        .services([Service::new(
            "service",
            async |_, _| Err("no answer".into()),
        )])
        .steps([Step::new(Stage::Devices, "", async |start| {
            // A file in the place of the directory of the accounts.
            let files = start.virtual_file_system;
            let users = "/system/accounts/users";
            files.remove(start.task, users).await.unwrap();
            write(start, users, "").await;
        })])
        .sessions([Session::console(SHELL)]);
    let events = events(system).await;
    let parts: Vec<_> = events
        .iter()
        .map(|event| event.split(':').next().unwrap())
        .collect();
    assert_eq!(
        parts,
        [
            "/devices/time/clock",
            "the accounts",
            "/devices/present/program",
            "service",
            "shell [] as 0"
        ],
        "{events:?}"
    );
}

/// The paths of the network clients that exist, and whether a program gets the network.
async fn network<F>(start: impl FnOnce(Start) -> F + 'static) -> Vec<String>
where
    F: Future<Output = Option<Network>> + 'static,
{
    let system = product()
        .network(start)
        .network_clients(Clients::plain())
        .services([Service::new("network", async |context, task| {
            let client = "/devices/network/http_client";
            let files = context.virtual_file_system;
            if files.get_statistics_for_task(task, &client).await.is_ok() {
                event("client");
            }
            if context.network_manager.is_some() {
                event("interface");
            }
            Ok(())
        })])
        .services([Service::new("", async |_, _| {
            event("service");
            Ok(())
        })
        .needs_network()]);
    events(system).await
}

fn network_with(start: Start, has_interface: bool) -> Option<Network> {
    let manager = Box::leak(Box::new(xila::network::initialize(
        start.task_manager,
        start.virtual_file_system,
        start.time_manager,
        &drivers_shared::devices::RandomDevice,
    )));
    Some(Network {
        manager,
        has_interface,
    })
}

#[task::test]
async fn a_product_with_an_interface_has_the_network() {
    let events = network(async |start| network_with(start, true)).await;
    assert_eq!(events, ["client", "interface", "service"]);
}

#[task::test]
async fn without_an_interface_only_the_clients_exist() {
    let events = network(async |start| network_with(start, false)).await;
    assert_eq!(events, ["client"]);
}

#[task::test]
async fn a_radio_that_does_not_answer_gives_no_network() {
    assert_eq!(network(async |_| None).await, [""; 0]);
}

#[task::test]
async fn a_screen_that_does_not_answer_gives_no_graphical_session() {
    let system = product()
        .graphics(async |_| None)
        .sessions([Session::graphical(DASHBOARD), Session::console(SHELL)]);
    assert_eq!(events(system).await, ["shell [] as 0"]);
}

#[test]
fn a_plan_finds_what_cannot_work() {
    let system = System::new("test", base())
        .devices([Device::new(
            "/devices/time/clock",
            &drivers_core::NullDevice,
        )])
        .accounts()
        .accounts()
        .network_clients(Clients::plain())
        .services([Service::new("time", async |_, _| Ok(())).needs_network()])
        .execute(DASHBOARD, &[], "root")
        .sessions([Session::graphical(SHELL)]);
    assert_eq!(
        system.plan().errors,
        [
            "/devices/time/clock is used two times",
            "the accounts is declared 2 times",
            "the network clients: there is no network",
            "/system/executables/dashboard: no such program",
            "time: there is no network",
            "/system/executables/shell: there are no graphics for the session",
            "/system/executables/shell: no such program",
            "a shutdown cannot end: there is no power device",
        ]
    );
    assert_eq!(
        System::new("test", base()).plan().errors,
        ["nothing runs: declare a program or a session"]
    );
}
