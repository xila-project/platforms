//! The startup steps that the headless Cortex-M boards share.
//!
//! The steps are macros, not functions. An asynchronous function adds one more
//! future to the startup of each board: on the STM32F746G-DISCO, functions took
//! 584 bytes of flash memory more than the copies (decision 0104). A macro
//! expands in the asynchronous `run` function of the board, which gives the
//! same code as a copy.
//!
//! The macros take variables only, because they use an argument more than one
//! time. Each step stops the startup with a panic when it cannot continue.

#![no_std]

#[doc(hidden)]
pub extern crate alloc;
#[doc(hidden)]
pub use xila;

use alloc::boxed::Box;
use core::pin::Pin;

/// Where the board mounts the command line shell.
pub const SHELL_PATH: &str = "/system/executables/command_line_shell";

/// Builds a future in its own heap block and hides its type.
///
/// The startup task never ends, and a future keeps the size of its largest
/// state. A state in its own block is free again after its step. The compiler
/// can also join the code of a step with the task, and the stack frame of the
/// task then has the size of the largest step, also while another step runs. A
/// virtual call keeps each step in its own frame.
#[inline(never)]
pub fn boxed<'a, F: Future + 'a>(
    build: impl FnOnce() -> F,
) -> Pin<Box<dyn Future<Output = F::Output> + 'a>> {
    Box::pin(build())
}

/// Creates the virtual file system on the root file system, for the life of
/// the firmware. Mounts the memory file systems of the devices and of the
/// system executables, creates the default directories and clears the temporary
/// storage. Gives a `&'static VirtualFileSystem`.
///
/// Reads the number of this start from `$random`. The board crate must depend on
/// `drivers_shared`.
#[macro_export]
macro_rules! mount_virtual_file_system {
    ($task_manager:ident, $users_manager:ident, $time_manager:ident, $root:ident, $random:ident, $task:ident) => {{
        use $crate::xila::{
            file_system::Path,
            memory_file_system,
            virtual_file_system::{self, AccessTimePolicy, MountOptions, VirtualFileSystem},
        };

        let node_generation = drivers_shared::standard_devices::node_generation($random)
            .await
            .expect("Failed to read the random device");
        let virtual_file_system: &'static VirtualFileSystem =
            $crate::alloc::boxed::Box::leak($crate::alloc::boxed::Box::new(
                virtual_file_system::initialize_with_options(
                    $task_manager,
                    $users_manager,
                    $time_manager,
                    $root,
                    node_generation,
                    MountOptions::new().with_access_time_policy(AccessTimePolicy::Never),
                )
                .expect("Failed to initialize the virtual file system"),
            ));
        virtual_file_system
            .mount_file_system(memory_file_system::FileSystem::new(), Path::DEVICES, $task)
            .await
            .expect("Failed to mount the in-memory device file system");
        virtual_file_system::hierarchy::create_default_hierarchy(virtual_file_system, $task)
            .await
            .expect("Failed to create the default hierarchy");
        virtual_file_system
            .mount_file_system(
                memory_file_system::FileSystem::new(),
                Path::SYSTEM_EXECUTABLES,
                $task,
            )
            .await
            .expect("Failed to mount the in-memory executable file system");
        virtual_file_system::hierarchy::clear_temporary(virtual_file_system, $task)
            .await
            .expect("Failed to clear temporary storage");
        virtual_file_system
    }};
}

/// Mounts the command line shell at [`SHELL_PATH`] and, with the
/// `console_management` feature of the board, the `transfer` executable in
/// `/applications/executables`. Then mounts the root shell and the `$path`
/// programs of the board there.
///
/// `sudo` starts programs of `/applications/executables` only, so the root
/// shell is there too. That directory is persistent: the macro gives the result
/// of this second mount, and a failure must not stop the startup.
///
/// The board crate must depend on `command_line_shell`, and on
/// `transfer_application` for its `console_management` feature.
#[macro_export]
macro_rules! mount_shells {
    ($executable_context:ident, $virtual_file_system:ident, $task:ident
        $(, $(#[$attribute:meta])* ($path:expr, $executable:expr))* $(,)?) => {{
        use $crate::xila::executable::mount_executables;

        mount_executables!(
            $executable_context,
            $virtual_file_system,
            $task,
            &[
                (&$crate::SHELL_PATH, command_line_shell::ShellExecutable),
                #[cfg(feature = "console_management")]
                (
                    &"/applications/executables/transfer",
                    transfer_application::TransferExecutable
                ),
            ]
        )
        .await
        .expect("Failed to mount the executables");

        mount_executables!(
            $executable_context,
            $virtual_file_system,
            $task,
            &[
                (
                    &"/applications/executables/command_line_shell",
                    command_line_shell::ShellExecutable
                ),
                $($(#[$attribute])* ($path, $executable),)*
            ]
        )
        .await
    }};
}

/// Starts the shell on the console. Gives its `JoinHandle`.
#[macro_export]
macro_rules! start_shell {
    ($virtual_file_system:ident, $executable_context:ident, $task:ident) => {{
        use $crate::xila::executable::{self, Standard};

        let standard = Standard::open(
            &"/devices/standard_io/input",
            &"/devices/standard_io/output",
            &"/devices/standard_io/error",
            $task,
            $virtual_file_system,
            $executable_context,
        )
        .await
        .expect("Failed to open the console");
        executable::execute(
            $executable_context,
            $crate::SHELL_PATH,
            $crate::alloc::vec![],
            standard,
            None,
        )
        .await
        .expect("Failed to start the shell")
    }};
}

/// Runs the shell on the console until the session ends.
#[macro_export]
macro_rules! run_shell_session {
    ($virtual_file_system:ident, $executable_context:ident, $task:ident) => {{
        use $crate::xila::log;

        let shell = $crate::start_shell!($virtual_file_system, $executable_context, $task);
        let status = shell.join().await;
        log::information!("The shell ended with status {status}");
    }};
}

/// Stops the tasks, commits the storage, then does the requested power action.
/// Continues only after a failure.
///
/// `$services` holds the tasks that the board started before the first session.
/// They continue to run during the shutdown.
#[macro_export]
macro_rules! shut_down {
    ($virtual_file_system:ident, $time_manager:ident, $task:ident, $services:ident) => {{
        use $crate::xila::{lifecycle, log};

        let supervisor = lifecycle::Supervisor {
            virtual_file_system: $virtual_file_system,
            time_manager: $time_manager,
            task: $task,
            services: &$services,
            budget: ::core::time::Duration::from_secs(5),
        };
        if let Err(error) = supervisor.run(&lifecycle::SYSTEM, &mut ()).await {
            log::error!("Shutdown failed: {error}; resources are retained");
        }
    }};
}
