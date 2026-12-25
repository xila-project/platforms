//! Dashboard with simulated data, for a visitor who has no Grafana server.
//!
//! The page answers the requests to a reserved address
//! (`demonstration_server.mjs`). Dashboard keeps its configuration in the home
//! of each user, so the image cannot contain it: the visitor chooses the name
//! of the account.
use alloc::format;
use startup_application::BUNDLES_PATH;
use wasm_bindgen::prelude::wasm_bindgen;
use xila::{
    authentication::{self, user::create_user},
    file_system::Permissions,
    io_error::Result,
    log,
    task::{self, TaskIdentifier},
    time::Duration,
    users::{self, UserIdentifier},
    virtual_file_system::{File, VirtualFileSystem},
};

const PACKAGE: &str = "dev.xila.dashboard";

/// Dashboard sends no request without a token. The page ignores its value.
const FILES: [(&str, &str); 2] = [
    (
        "configuration.json",
        r#"{"url":"https://demonstration.invalid","data_source":"demonstration","refresh_seconds":10,"dashboard":"packaging-line"}"#,
    ),
    ("token", "demonstration"),
];

/// The account of the start without a login, and its password. The account
/// exists only in the memory of the page.
const ACCOUNT: &str = "demonstration";
const STARTUP: &str = r#"{"shortcut":"dev.xila.dashboard/main","user":"demonstration"}"#;

#[wasm_bindgen(module = "/demonstration_server.mjs")]
extern "C" {
    /// Answer the requests of this page to the reserved address.
    #[wasm_bindgen(js_name = answerDemonstrationRequests)]
    pub fn answer_requests();
}

/// Give the simulated server to the Dashboard of `user`. `task` must be root.
async fn configure(
    file_system: &VirtualFileSystem,
    users_manager: &users::Manager,
    task: TaskIdentifier,
    user: UserIdentifier,
) -> Result<()> {
    let directory = file_system
        .ensure_user_application_directories(task, user, PACKAGE)
        .await?;
    let group = users_manager.get_user_primary_group(user)?;
    for (name, content) in FILES {
        let path = format!("{}/configuration/{name}", directory.as_str());
        File::write_to_path(file_system, task, path.as_str(), content.as_bytes()).await?;
        file_system
            .set_permissions(task, &path.as_str(), Permissions::USER_READ_WRITE)
            .await?;
        file_system
            .set_ownership(task, &path.as_str(), Some(user), Some(group))
            .await?;
    }
    Ok(())
}

/// Wait for the first account of a new disk, then configure its Dashboard. A
/// disk that has an account, or that does not contain Dashboard, keeps its
/// files.
pub async fn configure_first_account(
    file_system: &VirtualFileSystem,
    users_manager: &users::Manager,
    task: TaskIdentifier,
) {
    if users_manager.has_persistent_accounts() {
        return;
    }
    let shortcut = format!("{BUNDLES_PATH}/{PACKAGE}/shortcuts/main.json");
    if file_system
        .get_statistics_for_task(task, &shortcut.as_str())
        .await
        .is_err()
    {
        return;
    }
    // The first account gets this identifier.
    let Ok(user) = users_manager.get_new_private_user_identifier(&[]) else {
        return;
    };
    while users_manager.exists_user(user) != Ok(true) {
        if !xila::lifecycle::SYSTEM.is_running() {
            return;
        }
        task::Manager::sleep(Duration::from_millis(100)).await;
    }
    if let Err(error) = configure(file_system, users_manager, task, user).await {
        log::error!("Failed to configure the demonstration of Dashboard: {error}");
    }
}

/// Make Dashboard the startup application, with an account of its own.
pub async fn start_with_dashboard(
    context: &authentication::Context<'_>,
) -> authentication::Result<()> {
    let user = create_user(context, ACCOUNT, ACCOUNT, None).await?;
    let file_system = context.virtual_file_system;
    configure(file_system, context.users_manager, context.task, user)
        .await
        .map_err(authentication::Error::FailedToWriteUserFile)?;
    File::write_to_path(
        file_system,
        context.task,
        startup_application::CONFIGURATION_PATH,
        STARTUP.as_bytes(),
    )
    .await
    .map_err(authentication::Error::FailedToWriteUserFile)
}
