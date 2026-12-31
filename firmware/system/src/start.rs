//! The start of a product, in the order that the documentation of the crate gives.

use alloc::{boxed::Box, format, vec::Vec};
use core::time::Duration;

use drivers_shared::{root_file_system, standard_devices::mount_standard_devices};
use xila::{
    authentication,
    executable::{ExecutableContext, mount_executable},
    file_system::Path,
    lifecycle::{self, SYSTEM, Supervisor},
    log, memory_file_system, task, time, users,
    virtual_file_system::{
        self, AccessTimePolicy, MountOptions, VirtualFileSystem,
        hierarchy::{clear_temporary, create_default_hierarchy},
    },
};

use crate::{
    Base, Console, Managers, Program, Start, Storage, System, boxed, device,
    entry::{Boot, Order},
    program::Source,
};

/// How often [`Running::wait`] checks for a request to shut down.
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// The start of a product is complete.
pub struct Running {
    pub start: Start,
    pub context: &'static ExecutableContext,
    /// The tasks that a shutdown does not stop.
    system_tasks: Vec<task::TaskIdentifier>,
}

impl System {
    /// Starts the system and what runs on it, then waits for a request to shut down.
    /// Returns only after a failure of the shutdown.
    pub async fn run(self, task_manager: &'static task::Manager) {
        let running = boxed(|| self.start(task_manager)).await;
        running.wait(|| ()).await;
        if let Err(error) = running.shut_down(Duration::from_secs(5)).await {
            log::error!("Shutdown failed: {error}; resources are retained");
        }
    }

    /// Starts the system and what runs on it, from the current task.
    pub async fn start(self, task_manager: &'static task::Manager) -> Running {
        let task = task_manager.get_current_task_identifier().await;
        let mut system = self.0;
        let in_memory = system
            .programs
            .iter()
            .any(|program| program.path.starts_with(Path::SYSTEM_EXECUTABLES.as_str()));

        let declared = system.base.take().expect("A system starts one time");
        let start = boxed(|| base(declared, in_memory, task_manager, task)).await;
        for device in core::mem::take(&mut system.devices) {
            let (directory, name) = (device.directory, device.name);
            if let Err(error) = device::mount(start, device).await {
                (system.on_failure)(&format!("{directory}/{name}"), &error);
            }
        }
        let mut boot = Boot {
            start,
            system,
            context: None,
            #[cfg(feature = "graphics")]
            graphics: None,
            #[cfg(feature = "network")]
            network: None,
        };
        boot.run_before(Order::Programs).await;

        let context: &'static ExecutableContext = Box::leak(Box::new(ExecutableContext {
            formats: boot.system.formats,
            #[cfg(feature = "graphics")]
            graphics_manager: boot.graphics,
            #[cfg(feature = "network")]
            network_manager: boot
                .network
                .filter(|network| network.has_interface)
                .map(|network| network.manager),
            ..ExecutableContext::new(
                task_manager,
                start.users_manager,
                start.virtual_file_system,
                start.time_manager,
            )
        }));
        boot.context = Some(context);
        // `/applications/executables` is on the persistent storage, so an entry may be
        // there: Core uses the entry of an earlier start again, and keeps an entry that
        // can hold data of the user.
        for Program { path, source } in core::mem::take(&mut boot.system.programs) {
            let mounted = match source {
                Source::Device(make) => {
                    let device = make(context);
                    let path = Path::from_str(path);
                    mount_executable(start.virtual_file_system, task, path, device).await
                }
                Source::Mounted(mount) => mount(context, task, path).await,
            };
            if let Err(error) = mounted {
                boot.failed(path, &error);
            }
            // The calls of LittleFS complete at once. A frame that is due then renders
            // between two programs (xila-project/platforms#506).
            task::yield_now().await;
        }
        for (name, value) in [("PATH", boot.system.search_path), ("Host", "xila")] {
            task_manager
                .set_environment_variable(task, name, value)
                .expect("Failed to set the environment");
        }
        boot.run_before(Order::Services).await;
        // A shutdown stops each task that starts after this line.
        let system_tasks = task_manager.get_children(task).unwrap_or_default();
        boot.run_before(Order::Sessions).await;

        for session in &boot.system.sessions {
            // The product has no screen, or the screen did not answer.
            if session.graphical && !boot.has_graphics() {
                continue;
            }
            let session = *session;
            start
                .spawn(session.name, move |task| async move {
                    session.run(context, task).await;
                })
                .await
                .expect("Failed to spawn a session");
        }
        Running {
            start,
            context,
            system_tasks,
        }
    }
}

impl Running {
    /// Waits for a request to shut down. Calls `idle` ten times each second.
    pub async fn wait(&self, mut idle: impl FnMut()) {
        while SYSTEM.is_running() {
            idle();
            task::Manager::sleep(POLL_INTERVAL).await;
        }
    }

    /// Stops the sessions and the services in `budget`, commits the storage, then
    /// does the action of the request on the power device. Returns only after a
    /// failure.
    pub async fn shut_down(&self, budget: Duration) -> Result<(), lifecycle::Error> {
        let supervisor = Supervisor {
            virtual_file_system: self.start.virtual_file_system,
            time_manager: self.start.time_manager,
            task: self.start.task,
            services: &self.system_tasks,
            budget,
        };
        boxed(|| async move { supervisor.run(&SYSTEM, &mut ()).await }).await
    }
}

/// Starts the clock, the root file system and the standard devices.
async fn base(
    base: Base,
    programs_in_memory: bool,
    task_manager: &'static task::Manager,
    task: task::TaskIdentifier,
) -> Start {
    let users_manager: &'static users::Manager = Box::leak(Box::new(users::Manager::new()));
    let time_manager: &'static time::Manager = Box::leak(Box::new((base.clock.start)()));
    let (root, formatted, options) = match base.storage {
        Storage::Flash(device) => {
            let (root, formatted) =
                root_file_system::mount(device, root_file_system::OPTIONS).await;
            let options = MountOptions::new().with_access_time_policy(AccessTimePolicy::Never);
            (root, formatted, options)
        }
        Storage::Mounted(mount) => (mount(), false, MountOptions::new()),
    };
    log::information!("Xila: LittleFS mounted");
    task::yield_now().await;

    let virtual_file_system: &'static VirtualFileSystem = Box::leak(Box::new(
        virtual_file_system::initialize_with_options(
            task_manager,
            users_manager,
            time_manager,
            root,
            base.start_number,
            options,
        )
        .expect("Failed to initialize the virtual file system"),
    ));
    let in_memory = async |path: &'static Path| {
        virtual_file_system
            .mount_file_system(memory_file_system::FileSystem::new(), path, task)
            .await
            .expect("Failed to mount a file system in memory");
    };
    in_memory(Path::DEVICES).await;
    create_default_hierarchy(virtual_file_system, task)
        .await
        .expect("Failed to create the default hierarchy");
    if programs_in_memory {
        in_memory(Path::SYSTEM_EXECUTABLES).await;
    }
    clear_temporary(virtual_file_system, task)
        .await
        .expect("Failed to clear temporary storage");

    let Console {
        input,
        output,
        error,
    } = base.console;
    mount_standard_devices(
        virtual_file_system,
        task,
        input,
        output,
        error,
        base.clock.device,
        base.random,
    )
    .await;
    Start(Box::leak(Box::new(Managers {
        task_manager,
        users_manager,
        time_manager,
        virtual_file_system,
        task,
        formatted,
    })))
}

pub(crate) async fn accounts(boot: &Boot) {
    let context = authentication::Context {
        virtual_file_system: boot.start.virtual_file_system,
        task_manager: boot.start.task_manager,
        users_manager: boot.start.users_manager,
        task: boot.start.task,
    };
    if let Err(error) = authentication::load_all_users_and_groups(&context).await {
        boot.failed("the accounts", &error);
    }
}
