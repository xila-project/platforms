//! A native runtime whose disk names a startup application boots into it,
//! without the graphical shell or its login.
#![cfg(target_os = "linux")]

mod support;

use serde_json::json;
use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

drivers_std::instantiate_global_allocator!();

/// A seed disk holding only `/configuration/system/startup.json`, as root's,
/// mode 0644, as the image builder writes it.
fn seed(path: &Path, configuration: &str) {
    support::create_seed_image(path, |file_system| {
        for directory in ["/configuration", "/configuration/system"] {
            support::create_directory(file_system, directory, 0o755);
        }
        support::create_file(
            file_system,
            startup_application::CONFIGURATION_PATH,
            configuration.as_bytes(),
            0o644,
        );
    });
}

#[test]
fn the_startup_application_replaces_the_graphical_shell() {
    let directory = support::TempDirectory::new("xila-native-startup");
    seed(
        &directory.0.join("seed.img"),
        r#"{"command": "/applications/executables/settings", "user": "root"}"#,
    );
    let mut runtime = support::graphical::start(&directory);

    // Wait until the Settings window is on the screen.
    let deadline = Instant::now() + Duration::from_secs(30);
    let tasks = loop {
        assert!(
            runtime.is_running() && Instant::now() < deadline,
            "The startup application did not start: {}",
            runtime.log(),
        );
        if let Some(response) = runtime.request(&json!({"op": "diagnostics"})) {
            let tasks: Vec<String> = response["result"]["tasks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|task| task["name"].as_str().map(String::from))
                .collect();
            if tasks.iter().any(|name| name == "settings") {
                break tasks;
            }
        }
        thread::sleep(Duration::from_millis(100));
    };
    assert!(
        tasks.iter().any(|name| name == "Application session"),
        "{tasks:?}"
    );
    assert!(
        !tasks.iter().any(|name| name == "graphical_shell"),
        "{tasks:?}"
    );

    // No login form: the window on the screen is the application's.
    let elements = runtime.elements();
    assert!(!elements.is_empty());
    let names: Vec<&str> = elements
        .iter()
        .filter_map(|element| element["name"].as_str())
        .collect();
    assert!(!names.contains(&"Login"), "{names:?}");
    assert!(
        runtime
            .log()
            .contains("Startup application /applications/executables/settings"),
    );
}

#[test]
fn the_graphical_shell_starts_if_the_startup_application_is_missing() {
    let directory = support::TempDirectory::new("xila-native-startup-missing");
    seed(
        &directory.0.join("seed.img"),
        r#"{"command": "/applications/executables/missing", "user": "root"}"#,
    );
    let mut runtime = support::graphical::start(&directory);

    let deadline = Instant::now() + Duration::from_secs(30);
    while !runtime
        .request(&json!({"op": "diagnostics"}))
        .is_some_and(|response| {
            response["result"]["tasks"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|task| task["name"] == "graphical_shell")
        })
    {
        assert!(
            runtime.is_running() && Instant::now() < deadline,
            "The graphical shell did not start: {}",
            runtime.log(),
        );
        thread::sleep(Duration::from_millis(100));
    }
}
