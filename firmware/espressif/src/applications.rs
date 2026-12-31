//! The command-line shell, the optional native applications, the WebAssembly
//! runtime (`wasm-engine-wasmi` or `wasm-engine-wamr` feature), the package
//! installer (`package-installer` feature), the console transfer responder
//! (`console_management` feature), the `python` and `python_application`
//! commands (`python` feature) and statically linked C executables
//! (`native-linked` feature) mounted under `/applications/executables/`.
//!
//! They are mounted at `/applications/executables/<name>`, where the seed
//! image's shortcuts (`tools/fs_image/shortcuts`) and application bundles
//! expect them. Every board has the command-line shell there too: `sudo` starts
//! programs of this directory only, so this entry is the root shell, and the
//! terminal starts its shell from it. That directory is on the persistent
//! LittleFS partition, so an entry may already be there. Core's
//! `mount_executable` uses the entry of an earlier start again, without a write
//! to the storage, and keeps an entry that can hold data of the user, with a
//! warning.
//!
//! A failure never stops the start-up: the application is left out, with a
//! warning, and the sessions start.
//!
//! The LittleFS calls complete synchronously, so this start-up task would hold
//! the executor for the whole sequence. The boot splash drew one frame in about
//! 0.8 s on the classic WT32-SC01, measured before `mount_executable`. The task yields after each
//! entry, so that a frame that is due renders in between
//! (xila-project/platforms#506).

use xila::{
    executable::{ExecutableContext, ExecutableTrait, ExecutableWrapper, mount_executable},
    file_system::{CharacterDevice, Path},
    log, task,
    virtual_file_system::VirtualFileSystem,
};

/// Mounts the shell, the native applications and the WebAssembly runtime.
pub(crate) async fn mount(
    context: &'static ExecutableContext,
    task: task::TaskIdentifier,
    #[cfg(feature = "python")] external_memory: bool,
    #[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
    wasm_runner: crate::WasmRunner,
) {
    let virtual_file_system = context.virtual_file_system;
    mount_one(
        context,
        virtual_file_system,
        task,
        "/applications/executables/command_line_shell",
        command_line_shell::ShellExecutable,
    )
    .await;
    #[cfg(feature = "activity")]
    mount_one(
        context,
        virtual_file_system,
        task,
        "/applications/executables/activity",
        activity::ActivityExecutable,
    )
    .await;
    #[cfg(feature = "file-manager")]
    mount_one(
        context,
        virtual_file_system,
        task,
        "/applications/executables/file_manager",
        file_manager::FileManagerExecutable,
    )
    .await;
    #[cfg(feature = "settings")]
    mount_one(
        context,
        virtual_file_system,
        task,
        "/applications/executables/settings",
        settings::SettingsExecutable,
    )
    .await;
    #[cfg(feature = "terminal")]
    mount_one(
        context,
        virtual_file_system,
        task,
        "/applications/executables/terminal",
        terminal::TerminalExecutable,
    )
    .await;
    #[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
    {
        mount_device(
            virtual_file_system,
            task,
            crate::WASM_PATH,
            wasm_runner.device(),
        )
        .await;
    }
    #[cfg(feature = "package-installer")]
    mount_one(
        context,
        virtual_file_system,
        task,
        "/applications/executables/package",
        package::PackageExecutable,
    )
    .await;
    #[cfg(feature = "console_management")]
    mount_one(
        context,
        virtual_file_system,
        task,
        "/applications/executables/transfer",
        transfer_application::TransferExecutable,
    )
    .await;
    #[cfg(feature = "secure-shell-server")]
    mount_one(
        context,
        virtual_file_system,
        task,
        "/applications/executables/secure_shell",
        secure_shell_server::SecureShellExecutable,
    )
    .await;
    #[cfg(feature = "storage-format")]
    mount_one(
        context,
        virtual_file_system,
        task,
        "/applications/executables/format",
        storage_format::FormatExecutable,
    )
    .await;
    #[cfg(feature = "python")]
    {
        // The command sets its own group and permissions.
        const PATH: &str = "/applications/executables/python";
        // The heap of a script. The allocator puts it in the external RAM, if there is one.
        let heap_size = if external_memory {
            128 * 1024
        } else {
            32 * 1024
        };
        if let Err(error) = python::mount(context, task, PATH, heap_size).await {
            log::warning!("Xila: {PATH} is not mounted: {error}");
        }
        task::yield_now().await;
        // Each account can start the programs of installed packages.
        mount_one(
            context,
            virtual_file_system,
            task,
            "/applications/executables/python_application",
            python_application::PythonApplicationExecutable,
        )
        .await;
    }
    #[cfg(feature = "native-linked")]
    {
        mount_one(
            context,
            virtual_file_system,
            task,
            "/applications/executables/c_demo",
            c_demo::CDemoExecutable,
        )
        .await;
        mount_one(
            context,
            virtual_file_system,
            task,
            "/applications/executables/hexdump",
            hexdump::HexdumpExecutable,
        )
        .await;
    }
}

async fn mount_one(
    context: &'static ExecutableContext,
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
    path: &'static str,
    executable: impl ExecutableTrait + 'static,
) {
    let device = ExecutableWrapper::new(executable, context).leak();
    mount_device(virtual_file_system, task, path, device).await;
}

/// Only the wrapper is generic: one copy of this function serves every
/// application.
async fn mount_device(
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
    path: &'static str,
    device: &'static dyn CharacterDevice,
) {
    let path = Path::from_str(path);
    if let Err(error) = mount_executable(virtual_file_system, task, path, device).await {
        log::warning!("Xila: {path:?} is not mounted: {error}");
    }
    task::yield_now().await;
}
