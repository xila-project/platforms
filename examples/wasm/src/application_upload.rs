use alloc::{
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::task::{Context, Poll};

use js_sys::{Function, Promise};
use wasm_bindgen::{JsCast, JsValue, closure::Closure, prelude::wasm_bindgen};
use wasm_bindgen_futures::{JsFuture, future_to_promise};
use xila::{
    executable::{self, ExecutableContext, ExecutableTrait, Standard},
    file_system::{
        CharacterDevice, DirectBaseOperations, MountOperations, Permissions, ReadyEvents, Size,
    },
    task::{Manager, TaskIdentifier},
    users::{UserIdentifier, names::SUDO_GROUP_IDENTIFIER},
    virtual_file_system::{File, VirtualFileSystem, mount_static},
};
use xila_package_manifest::{
    IndexedManifest, MANIFEST_PATH, MAX_MANIFEST_BYTES, MAX_SHORTCUT_BYTES, Manifest,
};
use xila_package_reader::StreamingVerifier;

const UPLOAD_DIRECTORY: &str = "/temporary/sessions/browser-application";
const GUEST_PATH: &str = "/temporary/sessions/browser-application/guest.wasm";
const ARCHIVE_PATH: &str = "/temporary/sessions/browser-application/package.xpk";
const OUTPUT_PATH: &str = "/devices/standard_io/application_output";
const ERROR_PATH: &str = "/devices/standard_io/application_error";
const RUNNER: &str = "/applications/executables/wasm";
const TOP_LEVEL_SHORTCUT: &str = "shortcuts/main.json";
const MAXIMUM_UPLOAD_BYTES: usize = wasm::DEFAULT_SOURCE_LIMIT;

#[wasm_bindgen(module = "/application_upload.mjs")]
extern "C" {
    #[wasm_bindgen(catch, js_name = connectApplicationUpload)]
    fn register(run: &Function) -> Result<Function, JsValue>;

    /// Give output to the page. The page keeps only the end of it.
    #[wasm_bindgen(js_name = appendApplicationOutput)]
    fn append_output(bytes: &[u8], error: bool);

    /// Return the end of the standard error, and clear it.
    #[wasm_bindgen(js_name = takeErrorTail)]
    fn take_error_tail() -> String;

    /// Ask the user to replace an installed package.
    #[wasm_bindgen(js_name = confirmPackageUpgrade)]
    fn confirm_upgrade(name: &str, installed: Option<String>, offered: &str) -> Promise;
}

/// Standard output or standard error of the uploaded application. It sends the
/// bytes to the page and uses no space on the disk.
struct OutputDevice {
    error: bool,
}

impl DirectBaseOperations for OutputDevice {
    fn read(
        &self,
        _: &mut Context<'_>,
        _: &mut [u8],
        _: Size,
    ) -> Poll<xila::io_error::Result<usize>> {
        Poll::Ready(Ok(0))
    }

    fn write(
        &self,
        _: &mut Context<'_>,
        bytes: &[u8],
        _: Size,
    ) -> Poll<xila::io_error::Result<usize>> {
        append_output(bytes, self.error);
        Poll::Ready(Ok(bytes.len()))
    }
}

impl MountOperations for OutputDevice {}

impl CharacterDevice for OutputDevice {
    fn readiness(
        &self,
        _: &xila::file_system::Context,
        interests: ReadyEvents,
    ) -> xila::io_error::Result<Option<ReadyEvents>> {
        Ok(Some(interests))
    }
}

/// Mount the devices that receive the output of uploaded applications.
pub async fn mount_output(
    file_system: &'static VirtualFileSystem,
    task: TaskIdentifier,
) -> xila::io_error::Result<()> {
    mount_static!(
        file_system,
        task,
        &[
            (&OUTPUT_PATH, CharacterDevice, OutputDevice { error: false }),
            (&ERROR_PATH, CharacterDevice, OutputDevice { error: true }),
        ]
    )
    .await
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
                            .map(JsValue::from_bool)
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

/// Run one upload. The result is `false` when the user kept the installed
/// version of the package.
async fn request(
    context: &'static ExecutableContext,
    shell: TaskIdentifier,
    bytes: Vec<u8>,
    developer_mode: bool,
    starting: Function,
) -> Result<bool, String> {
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
) -> Result<bool, String> {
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
            if !install_package(context, task, &manifest).await? {
                return Ok(false);
            }
            package_arguments(context, task, &manifest).await?
        };

        let _ = starting.call0(&JsValue::UNDEFINED);
        let (guest, _) = context
            .task_manager
            .spawn(shell, "Uploaded application", None, async move |task| {
                let standard = open_standard(context, task, OUTPUT_PATH).await?;
                let guest = executable::execute(context, RUNNER, arguments, standard, None)
                    .await
                    .map_err(|error| format!("Could not start the application: {error}"))?;
                Ok::<_, String>(guest.join().await)
            })
            .await
            .map_err(|error| format!("Could not start the application: {error}"))?;
        match guest.join().await? {
            0 => Ok(true),
            status => Err(failure(
                format!(
                    "The application failed to start or run (exit status {})",
                    status.unsigned_abs()
                ),
                &take_error_tail(),
            )),
        }
    }
    .await;

    let _ = filesystem.remove(task, &path).await;
    let cleanup = filesystem.remove(task, &UPLOAD_DIRECTORY).await;
    let finished = outcome?;
    cleanup.map_err(|error| format!("Could not clear the uploaded file: {error}"))?;
    Ok(finished)
}

/// Open standard input, output and error for a child process. The page keeps the
/// end of standard error, so that a failure can report the reason.
async fn open_standard(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
    output: &str,
) -> Result<Standard<'static>, String> {
    Standard::open(
        &startup_application::NULL_DEVICE,
        &output,
        &ERROR_PATH,
        task,
        context.virtual_file_system,
        context,
    )
    .await
    .map_err(|error| format!("Could not open application input and output: {error}"))
}

/// The version of the installed bundle at `bundle`, if its manifest is readable.
async fn installed_version(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
    bundle: &str,
) -> Option<String> {
    let filesystem = context.virtual_file_system;
    let path = format!("{bundle}/{MANIFEST_PATH}");
    let size = filesystem
        .get_statistics_for_task(task, &path.as_str())
        .await
        .ok()?
        .size as usize;
    if size > MAX_MANIFEST_BYTES {
        return None;
    }
    let mut contents = vec![0; size];
    File::read_slice_from_path(filesystem, task, path.as_str(), &mut contents)
        .await
        .ok()?;
    // The installer verified the manifest. It can have members of a later version.
    let manifest = IndexedManifest::decode_signed(contents).ok()?;
    Some(manifest.version().to_string())
}

/// Install the staged archive. When a bundle of that name exists, ask the user
/// and upgrade it. The installer decides whether the archive is acceptable.
/// The result is `false` when the user refuses.
async fn install_package(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
    manifest: &Manifest,
) -> Result<bool, String> {
    let bundle = format!("{}/{}", startup_application::BUNDLES_PATH, manifest.name);
    let installed = context
        .virtual_file_system
        .get_statistics_for_task(task, &bundle.as_str())
        .await
        .is_ok();
    if installed {
        let version = installed_version(context, task, &bundle).await;
        let decision = JsFuture::from(confirm_upgrade(&manifest.name, version, &manifest.version));
        if !decision.await.is_ok_and(|decision| decision.is_truthy()) {
            return Ok(false);
        }
    }
    let operation = if installed { "upgrade" } else { "install" };
    let standard = open_standard(context, task, startup_application::NULL_DEVICE).await?;
    let installer = executable::execute(
        context,
        "/applications/executables/package",
        vec![operation.into(), ARCHIVE_PATH.into()],
        standard,
        None,
    )
    .await
    .map_err(|error| format!("Could not start the package installer: {error}"))?;
    if installer.join().await != 0 {
        let detail = take_error_tail();
        return Err(if detail.trim().is_empty() {
            "Package installation failed. Use an installable archive published by a configured registry.".into()
        } else {
            failure("Package installation failed".into(), &detail)
        });
    }
    // The next failure message is about the application only.
    take_error_tail();
    Ok(true)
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
