//! A program of the user posts a message, and the graphical shell shows it in a
//! banner.
#![cfg(all(target_os = "linux", feature = "notifications"))]

mod support;

use serde_json::{Value, json};
use std::{
    thread,
    time::{Duration, Instant},
};
use support::graphical::Graphical;
use xila::authentication::seed::{SEED_PENDING_CONTENT, SEED_PENDING_PATH};

drivers_std::instantiate_global_allocator!();

const SHORTCUTS: &str = "/configuration/shared/applications/shortcuts";
const TITLE: &str = "Rain in one hour";

/// Wait for a visible element that has `text` in its name or text.
fn wait_for(runtime: &mut Graphical, text: &str) -> Value {
    // A debug build hashes passwords slowly.
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let has_text = |value: &Value| value.as_str().is_some_and(|value| value.contains(text));
        let mut elements = runtime.elements();
        elements.retain(|element| element["visible"] == true);
        // The last element is on top.
        if let Some(element) = elements
            .iter()
            .rfind(|element| has_text(&element["name"]) || has_text(&element["text"]))
        {
            return element.clone();
        }
        assert!(
            runtime.is_running() && Instant::now() < deadline,
            "{text:?} did not appear: {elements:#?}\n{}",
            runtime.log(),
        );
        thread::sleep(Duration::from_millis(100));
    }
}

fn click(runtime: &mut Graphical, text: &str) {
    let element = wait_for(runtime, text);
    let bounds: Vec<i64> = element["clipped_bounds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_i64().unwrap())
        .collect();
    let response = runtime.request(&json!({
        "op": "pointer_click",
        "x": (bounds[0] + bounds[2]) / 2,
        "y": (bounds[1] + bounds[3]) / 2,
    }));
    assert_eq!(response.unwrap()["ok"], true);
    thread::sleep(Duration::from_millis(300));
}

fn fill(runtime: &mut Graphical, field: &str, text: &str) {
    click(runtime, field);
    let response = runtime.request(&json!({"op": "text", "text": text}));
    assert_eq!(response.unwrap()["ok"], true);
    thread::sleep(Duration::from_millis(300));
}

#[test]
fn the_shell_shows_the_message_of_a_program() {
    let directory = support::TempDirectory::new("xila-native-notifications");
    support::create_seed_image(&directory.0.join("seed.img"), |file_system| {
        for path in [
            "/system",
            "/configuration",
            "/configuration/applications",
            "/configuration/shared",
            "/configuration/shared/applications",
            SHORTCUTS,
        ] {
            support::create_directory(file_system, path, 0o755);
        }
        support::create_directory(file_system, "/system/accounts", 0o700);
        support::create_file(file_system, SEED_PENDING_PATH, SEED_PENDING_CONTENT, 0o644);
        // The assistant already ran, so the login shows the desk.
        let marker = "/configuration/applications/first_boot_assistant";
        support::create_file(file_system, marker, b"", 0o644);
        let shortcut = json!({
            "name": "Weather",
            "command": "/applications/executables/command_line_shell",
            "arguments": ["-c", format!("echo \"2{TITLE}\" > /devices/notifications")],
            "terminal": false,
            "icon_string": "W",
            "icon_color": [0, 0, 0],
        });
        support::create_file(
            file_system,
            &format!("{SHORTCUTS}/weather.json"),
            shortcut.to_string().as_bytes(),
            0o644,
        );
    });
    let mut runtime = support::graphical::start(&directory);

    fill(&mut runtime, "User name", "tester");
    fill(&mut runtime, "New password", "a long password");
    fill(&mut runtime, "Confirm the new password", "a long password");
    click(&mut runtime, "Create account");

    click(&mut runtime, "Weather");
    wait_for(&mut runtime, TITLE);
    // The shell is a native program, so it has no verified name.
    wait_for(&mut runtime, "Not verified");
}
