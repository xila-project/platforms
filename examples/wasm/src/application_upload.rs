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
    file_system::Permissions,
    task::{Manager, TaskIdentifier},
    users::{UserIdentifier, names::SUDO_GROUP_IDENTIFIER},
    virtual_file_system::File,
};
use xila_package_manifest::{MAX_SHORTCUT_BYTES, Manifest, is_bundle_executable};
use xila_package_reader::StreamingVerifier;

const UPLOAD_DIRECTORY: &str = "/temporary/sessions/browser-application";
const GUEST_PATH: &str = "/temporary/sessions/browser-application/guest.wasm";
const ARCHIVE_PATH: &str = "/temporary/sessions/browser-application/package.xpk";
const RUNNER: &str = "/applications/executables/wasm";
const TOP_LEVEL_SHORTCUT: &str = "shortcuts/main.json";
const MAXIMUM_UPLOAD_BYTES: usize = wasm::DEFAULT_SOURCE_LIMIT;

#[wasm_bindgen(inline_js = r#"
export async function registerXilaApplicationUpload(run) {
    const { connectApplicationUpload } = await import(new URL('./application_upload.mjs', document.baseURI));
    return connectApplicationUpload(run);
}
"#)]
extern "C" {
    #[wasm_bindgen(catch, js_name = registerXilaApplicationUpload)]
    async fn register(run: &Function) -> Result<Function, JsValue>;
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
            let disconnect = register(callback.as_ref().unchecked_ref()).await;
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
        return Err("Choose an application file from 1 byte to 4 MiB.".into());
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
    let permissions = Permissions::USER_FULL;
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
            filesystem
                .set_permissions(
                    task,
                    UPLOAD_DIRECTORY,
                    Permissions::from_octal(0o755).unwrap(),
                )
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
        let (guest, _) = context
            .task_manager
            .spawn(shell, "Uploaded application", None, async move |task| {
                let standard = open_standard(context, task).await?;
                let guest = executable::execute(context, RUNNER, arguments, standard, None)
                    .await
                    .map_err(|error| format!("Could not start the application: {error}"))?;
                match guest.join().await {
                    0 => Ok(()),
                    status => Err(format!(
                        "The application failed to start or run (exit status {}).",
                        status.unsigned_abs()
                    )),
                }
            })
            .await
            .map_err(|error| format!("Could not start the application: {error}"))?;
        guest.join().await
    }
    .await;

    let _ = filesystem.remove(task, &path).await;
    let cleanup = filesystem.remove(task, &UPLOAD_DIRECTORY).await;
    outcome.and(cleanup.map_err(|error| format!("Could not clear the uploaded file: {error}")))
}

async fn open_standard(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
) -> Result<Standard<'static>, String> {
    let null = startup_application::NULL_DEVICE;
    Standard::open(
        &null,
        &null,
        &null,
        task,
        context.virtual_file_system,
        context,
    )
    .await
    .map_err(|error| format!("Could not open application input and output: {error}"))
}

async fn install_package(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
) -> Result<(), String> {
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
        return Err("Package installation failed. Use an installable archive published by a configured registry.".into());
    }
    Ok(())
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
        if let Ok(text) = core::str::from_utf8(&contents)
            && let Ok(program) = startup_application::parse_shortcut(text, Some(&bundle))
            && program.command == RUNNER
            && let Some(path) = program.arguments.first()
            && let Some(relative) = path
                .strip_prefix(&bundle)
                .and_then(|path| path.strip_prefix('/'))
            && is_bundle_executable(relative)
            && manifest.file(relative).is_some()
        {
            // Only the authenticated executable goes to the runner parser.
            // The remaining shortcut arguments go directly to the guest.
            let mut arguments = program.arguments.into_iter();
            let executable = arguments.next().unwrap();
            return Ok(core::iter::once(executable)
                .chain(core::iter::once("--".into()))
                .chain(arguments)
                .collect());
        }
    }

    let mut executables = manifest
        .files
        .iter()
        .filter(|file| is_bundle_executable(&file.path));
    if let Some(file) = executables.next()
        && executables.next().is_none()
    {
        return Ok(vec![format!("{bundle}/{}", file.path)]);
    }
    Err("Package installed, but it has no single executable or usable main shortcut. Open it from the Xila desktop.".into())
}
