use alloc::{
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use js_sys::{Function, Promise};
use wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use wasm_bindgen_futures::future_to_promise;
use xila::{
    executable::{self, ExecutableContext, ExecutableTrait, Standard},
    file_system::{AccessFlags, CreateFlags, Flags, Permissions, Position},
    task::{Manager, TaskIdentifier},
    users::{UserIdentifier, names::SUDO_GROUP_IDENTIFIER},
    virtual_file_system::File,
};
use xila_package_manifest::{MAX_SHORTCUT_BYTES, Manifest};
use xila_package_reader::StreamingVerifier;

const UPLOAD_DIRECTORY: &str = "/temporary/sessions/browser-application";
const GUEST_PATH: &str = "/temporary/sessions/browser-application/guest.wasm";
const ARCHIVE_PATH: &str = "/temporary/sessions/browser-application/package.xpk";
const STANDARD_ERROR_PATH: &str = "/temporary/sessions/browser-application/stderr.log";
const STANDARD_ERROR_TAIL_BYTES: usize = 256;
const RUNNER: &str = "/applications/executables/wasm";
const TOP_LEVEL_SHORTCUT: &str = "shortcuts/main.json";
const MAXIMUM_UPLOAD_BYTES: usize = wasm::DEFAULT_SOURCE_LIMIT;

#[wasm_bindgen(module = "/application_upload.mjs")]
extern "C" {
    #[wasm_bindgen(catch, js_name = connectApplicationUpload)]
    fn register(run: &Function) -> Result<Function, JsValue>;
}

pub struct BrowserShell;

impl ExecutableTrait for BrowserShell {
    fn main(standard: Standard<'static>, arguments: Vec<String>) -> executable::MainFuture {
        Box::pin(async move {
            let context = standard.context;
            let shell = context.task_manager.get_current_task_identifier().await;
            if context.task_manager.get_parent(shell) != Ok(Manager::ROOT_TASK_IDENTIFIER) {
                return graphical_shell::ShellExecutable::main(standard, arguments).await;
            }
            let callback = Closure::<dyn Fn(Vec<u8>, bool, Function) -> Promise>::new(
                move |bytes, developer_mode, starting| {
                    future_to_promise(async move {
                        let outcome =
                            request(context, shell, bytes, developer_mode, starting).await;
                        outcome
                            .map(|()| JsValue::UNDEFINED)
                            .map_err(|error| JsValue::from_str(&error))
                    })
                },
            );
            let disconnect = register(callback.as_ref().unchecked_ref());
            if disconnect.is_err() {
                xila::log::warning!("Could not load browser application upload controls");
            }
            let result = graphical_shell::ShellExecutable::main(standard, arguments).await;
            if let Ok(disconnect) = disconnect {
                let _ = disconnect.call0(&JsValue::UNDEFINED);
            }
            result
        })
    }
}

async fn request(
    context: &'static ExecutableContext,
    shell: TaskIdentifier,
    bytes: Vec<u8>,
    developer_mode: bool,
    starting: Function,
) -> Result<(), String> {
    let manager = context.task_manager;
    if !xila::lifecycle::SYSTEM.is_running() {
        return Err("Xila is shutting down.".into());
    }
    // The shell sets User only after login. Starting a child of that shell
    // preserves its ordinary account identity and environment.
    let user = manager
        .get_user(shell)
        .ok()
        .filter(|_| manager.get_environment_variable(shell, "User").is_ok())
        .ok_or("Log in to Xila before running an application.")?;
    if user == UserIdentifier::ROOT {
        return Err("Log in with a non-root Xila account to run applications.".into());
    }
    if !developer_mode
        && !context
            .users_manager
            .is_in_group(user, SUDO_GROUP_IDENTIFIER)
    {
        return Err("Use a Xila administrator account to install a package.".into());
    }
    if bytes.is_empty() || bytes.len() > MAXIMUM_UPLOAD_BYTES {
        return Err(format!(
            "Choose an application file from 1 byte to {} MiB.",
            MAXIMUM_UPLOAD_BYTES / (1024 * 1024)
        ));
    }
    // The page can authorize a verified package install on its browser disk.
    // Use the boot task for private staging and for the normal installer.
    let (upload, _) = manager
        .spawn(
            Manager::ROOT_TASK_IDENTIFIER,
            "Browser application upload",
            None,
            async move |task| upload(context, task, shell, bytes, developer_mode, starting).await,
        )
        .await
        .map_err(|error| format!("Could not schedule the application upload: {error}"))?;
    upload.join().await
}

async fn upload(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
    shell: TaskIdentifier,
    bytes: Vec<u8>,
    developer_mode: bool,
    starting: Function,
) -> Result<(), String> {
    let filesystem = context.virtual_file_system;
    let path = if developer_mode {
        GUEST_PATH
    } else {
        ARCHIVE_PATH
    };
    // Only the boot task can list or change this directory. The guest runs as
    // the shell user, so other users need permission to enter it.
    let permissions = Permissions::from_octal(0o711).unwrap();
    filesystem
        .create_directory_with_permissions(task, &UPLOAD_DIRECTORY, permissions)
        .await
        .map_err(|error| format!("Could not create temporary upload storage: {error}"))?;

    let outcome = async {
        File::write_to_path(filesystem, task, path, &bytes)
            .await
            .map_err(|error| {
                format!("Could not copy the application to the browser disk: {error}")
            })?;
        let arguments = if developer_mode {
            drop(bytes);
            // The desktop account can read the module. Only the boot task
            // can replace it within this directory.
            filesystem
                .set_permissions(task, path, Permissions::from_octal(0o644).unwrap())
                .await
                .map_err(|error| error.to_string())?;
            vec!["--developer-mode".into(), GUEST_PATH.into()]
        } else {
            let manifest = read_archive_manifest(&bytes)?;
            drop(bytes);
            install_package(context, task).await?;
            package_arguments(context, task, &manifest).await?
        };

        let _ = starting.call0(&JsValue::UNDEFINED);
        let user = context
            .task_manager
            .get_user(shell)
            .map_err(|error| format!("Could not identify the signed-in user: {error}"))?;
        create_error_capture(context, task, user).await?;
        let (guest, _) = context
            .task_manager
            .spawn(shell, "Uploaded application", None, async move |task| {
                let standard = open_standard(context, task).await?;
                let guest = executable::execute(context, RUNNER, arguments, standard, None)
                    .await
                    .map_err(|error| format!("Could not start the application: {error}"))?;
                Ok::<_, String>(guest.join().await)
            })
            .await
            .map_err(|error| format!("Could not start the application: {error}"))?;
        match guest.join().await? {
            0 => Ok(()),
            status => Err(failure(
                format!(
                    "The application failed to start or run (exit status {})",
                    status.unsigned_abs()
                ),
                &read_error_tail(context, task).await,
            )),
        }
    }
    .await;

    let _ = filesystem.remove(task, &path).await;
    // The capture file does not exist when the operation failed early.
    let _ = filesystem.remove(task, &STANDARD_ERROR_PATH).await;
    let cleanup = filesystem.remove(task, &UPLOAD_DIRECTORY).await;
    outcome.and(cleanup.map_err(|error| format!("Could not clear the uploaded file: {error}")))
}

/// Open standard input, output and error for a child process. Standard error
/// goes to a capture file so that a failure can report the real reason. The
/// caller creates the capture file with [`create_error_capture`] first.
async fn open_standard(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
) -> Result<Standard<'static>, String> {
    let null = startup_application::NULL_DEVICE;
    Standard::open(
        &null,
        &null,
        &STANDARD_ERROR_PATH,
        task,
        context.virtual_file_system,
        context,
    )
    .await
    .map_err(|error| format!("Could not open application input and output: {error}"))
}

/// Create an empty error capture file that only `owner` and the boot task can
/// access. The owner can write to it, and only the boot task can read it.
async fn create_error_capture(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
    owner: UserIdentifier,
) -> Result<(), String> {
    let filesystem = context.virtual_file_system;
    let error = |error| format!("Could not create the error capture file: {error}");
    // Restrict the file from its creation on.
    File::open_with_permissions(
        filesystem,
        task,
        STANDARD_ERROR_PATH,
        Flags::new(AccessFlags::Write, Some(CreateFlags::CREATE_TRUNCATE), None),
        Permissions::from_octal(0o200).unwrap(),
    )
    .await
    .map_err(error)?
    .close(filesystem)
    .await
    .map_err(error)?;
    filesystem
        .set_ownership(task, STANDARD_ERROR_PATH, Some(owner), None)
        .await
        .map_err(error)
}

/// Read the last bytes of the error capture file for a failure message. The
/// memory use does not depend on the size of the file.
async fn read_error_tail(context: &'static ExecutableContext, task: TaskIdentifier) -> String {
    let filesystem = context.virtual_file_system;
    let mut tail = [0; STANDARD_ERROR_TAIL_BYTES];
    let mut length = 0;
    let flags = Flags::new(AccessFlags::Read, None, None);
    if let Ok(mut file) = File::open(filesystem, task, STANDARD_ERROR_PATH, flags).await {
        // A seek to the end gives the size of the capture.
        if let Ok(size) = file.set_position(&Position::End(0)).await {
            let start = size.saturating_sub(STANDARD_ERROR_TAIL_BYTES as u64);
            if file.set_position(&Position::Start(start)).await.is_ok() {
                while length < tail.len() {
                    match file.read(&mut tail[length..]).await {
                        Ok(0) | Err(_) => break,
                        Ok(count) => length += count,
                    }
                }
            }
        }
        let _ = file.close(filesystem).await;
    }
    String::from_utf8_lossy(&tail[..length]).into_owned()
}

async fn install_package(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
) -> Result<(), String> {
    create_error_capture(context, task, UserIdentifier::ROOT).await?;
    let standard = open_standard(context, task).await?;
    let installer = executable::execute(
        context,
        "/applications/executables/package",
        vec!["install".into(), ARCHIVE_PATH.into()],
        standard,
        None,
    )
    .await
    .map_err(|error| format!("Could not start the package installer: {error}"))?;
    if installer.join().await != 0 {
        let detail = read_error_tail(context, task).await;
        return Err(if detail.trim().is_empty() {
            "Package installation failed. Use an installable archive published by a configured registry.".into()
        } else {
            failure("Package installation failed".into(), &detail)
        });
    }
    Ok(())
}

/// Add the captured standard error, if any, to a failure message.
fn failure(summary: String, detail: &str) -> String {
    match detail.trim() {
        "" => format!("{summary}."),
        detail => format!("{summary}: {detail}"),
    }
}

fn read_archive_manifest(bytes: &[u8]) -> Result<Manifest, String> {
    let mut reader = StreamingVerifier::new(None);
    for block in bytes.as_chunks::<512>().0 {
        reader
            .push(block)
            .map_err(|error| format!("Invalid package archive: {error:?}"))?;
        if let Some(manifest) = reader.manifest() {
            // Use this inventory only after the installer has authenticated
            // the same archive and activated its bundle.
            return manifest
                .to_manifest()
                .map_err(|error| format!("Invalid package manifest: {error:?}"));
        }
    }
    Err("The package archive has no manifest.".into())
}

async fn package_arguments(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
    manifest: &Manifest,
) -> Result<Vec<String>, String> {
    let bundle = format!("{}/{}", startup_application::BUNDLES_PATH, manifest.name);
    let mut shortcut_text: Option<String> = None;
    if let Some(shortcut) = manifest
        .file(TOP_LEVEL_SHORTCUT)
        .filter(|file| file.size <= MAX_SHORTCUT_BYTES)
    {
        let path = format!("{bundle}/{TOP_LEVEL_SHORTCUT}");
        let mut contents = vec![0; shortcut.size as usize];
        File::read_slice_from_path(
            context.virtual_file_system,
            task,
            path.as_str(),
            &mut contents,
        )
        .await
        .map_err(|error| {
            format!("Package installed, but could not read its main shortcut: {error}")
        })?;
        if let Ok(text) = core::str::from_utf8(&contents) {
            shortcut_text = Some(text.to_string());
        }
    }
    let file_paths: Vec<&str> = manifest
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    crate::application_upload_select::select_executable(
        &file_paths,
        shortcut_text.as_deref(),
        &bundle,
    )
}
