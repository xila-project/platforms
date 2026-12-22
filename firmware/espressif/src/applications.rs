//! The optional native applications, the WebAssembly runtime
//! (`wasm-engine-wasmi` or `wasm-engine-wamr` feature), the package installer
//! (`package-installer` feature), the console transfer responder
//! (`development_transfer` feature) and statically linked C executables
//! (`native-linked` feature) mounted under `/applications/executables/`.
//!
//! They are mounted at `/applications/executables/<name>`, where the seed
//! image's shortcuts (`tools/fs_image/shortcuts`) and application bundles
//! expect them; the terminal starts the command-line shell from there too. That
//! directory is on the persistent LittleFS partition, so an entry may already
//! be there:
//!
//! - an executable entry, which an earlier boot mounted: it is replaced;
//! - anything else (a file, a directory or a link): it is user data, so it is
//!   kept, and that application is not mounted, with a warning.
//!
//! A failure never stops the start-up: the application is left out, with a
//! warning, and the sessions start.
//!
//! The LittleFS calls complete synchronously, so this start-up task would hold
//! the executor for the whole sequence: about 0.8 s on the classic WT32-SC01,
//! during which the boot splash drew one frame. The task yields after each
//! file system call, so that a frame that is due renders in between
//! (xila-project/platforms#506).

use alloc::boxed::Box;
use xila::{
    executable::{ExecutableContext, ExecutableTrait, ExecutableWrapper},
    file_system::{Kind, Permissions},
    log, task,
    virtual_file_system::{ItemStatic, VirtualFileSystem},
};

/// Mounts the native applications and WebAssembly runtime.
pub(crate) async fn mount(
    context: &'static ExecutableContext,
    task: task::TaskIdentifier,
    #[cfg(any(feature = "wasm-engine-wasmi", feature = "wasm-engine-wamr"))]
    wasm_runner: crate::WasmRunner,
) {
    let virtual_file_system = context.virtual_file_system;
    #[cfg(feature = "terminal")]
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
        mount_application(virtual_file_system, task, crate::WASM_PATH, || {
            wasm_runner.device()
        })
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
    #[cfg(feature = "development_transfer")]
    mount_one(
        context,
        virtual_file_system,
        task,
        "/applications/executables/transfer",
        transfer_application::TransferExecutable,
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
    #[cfg(feature = "firmware-update")]
    mount_one(
        context,
        virtual_file_system,
        task,
        "/applications/executables/firmware",
        crate::firmware_update::FirmwareExecutable,
    )
    .await;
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

#[allow(dead_code, reason = "The WebAssembly runtime uses a static mount.")]
async fn mount_one(
    context: &'static ExecutableContext,
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
    path: &'static str,
    executable: impl ExecutableTrait + 'static,
) {
    mount_application(virtual_file_system, task, path, || {
        let wrapper = ExecutableWrapper::new(executable, context);
        ItemStatic::CharacterDevice(Box::leak(Box::new(wrapper)))
    })
    .await;
}

async fn mount_application(
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
    path: &'static str,
    item: impl FnOnce() -> ItemStatic,
) {
    // Only the item construction is generic: one copy of the file system
    // steps serves every application.
    if prepare_entry(virtual_file_system, task, path).await {
        create_entry(virtual_file_system, task, path, item()).await;
    }
}

/// Removes the entry of an earlier boot. Returns whether the path is free.
async fn prepare_entry(
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
    path: &'static str,
) -> bool {
    let statistics = virtual_file_system
        .get_statistics_for_task(task, &path)
        .await;
    task::yield_now().await;
    match statistics {
        Ok(statistics) if statistics.kind == Kind::CharacterDevice => {
            // An earlier boot's mount: replace it.
            let removed = virtual_file_system.remove(task, path).await;
            task::yield_now().await;
            if let Err(error) = removed {
                log::warning!("Xila: {path} is not mounted: cannot replace the old entry: {error}");
                return false;
            }
            true
        }
        Ok(statistics) => {
            log::warning!(
                "Xila: {path} is not mounted: it holds a {:?}, which is kept",
                statistics.kind
            );
            false
        }
        Err(xila::io_error::Kind::NotFound) => true,
        Err(error) => {
            log::warning!("Xila: {path} is not mounted: {error}");
            false
        }
    }
}

/// Creates the entry with its final permissions: one LittleFS write fewer
/// than a separate `set_permissions`.
async fn create_entry(
    virtual_file_system: &'static VirtualFileSystem,
    task: task::TaskIdentifier,
    path: &'static str,
    item: ItemStatic,
) {
    if let Err(error) = virtual_file_system
        .mount_static_with_permissions(task, path, item, Permissions::EXECUTABLE)
        .await
    {
        log::warning!("Xila: {path} is not mounted: {error}");
    }
    task::yield_now().await;
}
