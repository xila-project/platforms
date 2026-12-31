//! The declaration of a product, and the one place that knows how it starts.
//!
//! A product says what it has: a [`System`] with devices, subsystems, programs,
//! services and what runs. The order of the calls has no effect. [`System::start`]
//! always uses this order:
//!
//! 1. The clock, the root file system, `/devices` and the default directories.
//! 2. The standard devices, then the declared [`Device`]s. [`Stage::Devices`]
//! 3. The accounts. [`Stage::Accounts`]
//! 4. The graphics, the saved appearance and the splash screen. [`Stage::Graphics`]
//! 5. The network and its clients.
//! 6. The [`Program`]s, the environment and the time zone. [`Stage::Programs`]
//! 7. The [`Service`]s. The ones of the system continue to run during a shutdown.
//!    [`Stage::Services`]
//! 8. The end of the splash screen, then what runs: a startup application or the
//!    [`Session`]s.
//!
//! A [`Stage`] is an extension point: a [`Step`] adds the code of one product at
//! the end of a stage.
//!
//! A product pays only for what it declares. Each declaration holds the function
//! that starts it, so the linker removes the subsystems that no product names.
//!
//! A failure of the storage, the standard devices or the environment stops the
//! start with a panic. A failure of anything else gives a message in the log, and
//! the start continues, unless [`System::on_failure`] does something else.

#![no_std]

extern crate alloc;

mod application;
mod clock;
mod device;
mod entry;
#[cfg(feature = "graphics")]
pub mod graphics;
#[cfg(feature = "network")]
mod network;
#[cfg(not(target_os = "none"))]
mod plan;
mod program;
mod service;
mod session;
mod start;

use alloc::{boxed::Box, string::String, vec::Vec};
use core::{fmt::Display, pin::Pin};

use entry::{Entry, Order, plan_name};
use startup_application::Configuration;
use xila::{
    file_system::{CharacterDevice, DirectBlockDevice},
    little_fs, log, task, time, users,
    virtual_file_system::VirtualFileSystem,
};

pub use clock::Clock;
pub use device::Device;
pub use entry::spawn;
#[cfg(feature = "network")]
pub use network::{Clients, Network};
#[cfg(not(target_os = "none"))]
pub use plan::Plan;
pub use program::Program;
pub use service::Service;
pub use session::{Session, exit_status};
pub use start::Running;

/// What a step of the start can use: the [`Managers`]. It is one pointer, because each
/// step keeps a copy.
#[derive(Clone, Copy)]
pub struct Start(&'static Managers);

impl core::ops::Deref for Start {
    type Target = Managers;

    fn deref(&self) -> &Managers {
        self.0
    }
}

#[non_exhaustive]
pub struct Managers {
    pub task_manager: &'static task::Manager,
    pub users_manager: &'static users::Manager,
    pub time_manager: &'static time::Manager<'static>,
    pub virtual_file_system: &'static VirtualFileSystem,
    /// The task of root that starts the system.
    pub task: task::TaskIdentifier,
    /// Whether this start formatted the storage.
    pub formatted: bool,
}

/// A future in its own heap block, with a hidden type.
pub type BoxedFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// Builds a future in its own heap block and hides its type.
///
/// The start task never ends, and a future keeps the size of its largest state. A
/// state in its own block is free again after its step. The compiler can also join
/// the code of a step with the task that awaits it, whose stack frame then has the
/// size of the largest step. A virtual call keeps each step in its own frame.
#[inline(never)]
pub fn boxed<'a, F: Future + 'a>(build: impl FnOnce() -> F) -> BoxedFuture<'a, F::Output> {
    Box::pin(build())
}

/// Where the root file system is.
pub enum Storage {
    /// A flash memory. The start formats it if it is blank, and stops if it holds
    /// something else. Reads do not write an access time.
    Flash(&'static dyn DirectBlockDevice),
    /// A file system that the product mounts. The function runs at the start.
    Mounted(Box<dyn FnOnce() -> little_fs::FileSystem>),
}

/// The devices of the console. The errors go to the output, unless there is a separate
/// device for them.
pub struct Console {
    input: &'static dyn CharacterDevice,
    output: &'static dyn CharacterDevice,
    error: &'static dyn CharacterDevice,
}

impl Console {
    pub fn new(input: &'static dyn CharacterDevice, output: &'static dyn CharacterDevice) -> Self {
        Self {
            input,
            output,
            error: output,
        }
    }

    pub fn error(mut self, device: &'static dyn CharacterDevice) -> Self {
        self.error = device;
        self
    }
}

/// What each product must have.
pub struct Base {
    storage: Storage,
    clock: Clock,
    console: Console,
    random: &'static dyn CharacterDevice,
    start_number: u32,
}

impl Base {
    /// `random` is `/devices/random/source`. It must refuse a read if it has no source of
    /// entropy. `start_number` is different at each start. It is not secret.
    pub fn new(
        storage: Storage,
        clock: Clock,
        console: Console,
        random: &'static dyn CharacterDevice,
        start_number: u32,
    ) -> Self {
        Self {
            storage,
            clock,
            console,
            random,
            start_number,
        }
    }
}

/// An extension point: the end of a stage of the start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// All devices are mounted.
    Devices,
    /// The accounts are loaded.
    Accounts,
    /// The screen shows the splash screen, if the product has one.
    Graphics,
    /// The programs are mounted and the environment is set. No service runs.
    Programs,
    /// The services run. No session runs.
    Services,
}

/// Code that only one product has, at the end of a [`Stage`].
pub struct Step(Entry);

impl Step {
    /// The name is for the plan.
    pub fn new<F: Future<Output = ()> + 'static>(
        stage: Stage,
        name: &'static str,
        run: impl FnOnce(Start) -> F + 'static,
    ) -> Self {
        let order = match stage {
            Stage::Devices => Order::AfterDevices,
            Stage::Accounts => Order::AfterAccounts,
            Stage::Graphics => Order::AfterGraphics,
            Stage::Programs => Order::AfterPrograms,
            Stage::Services => Order::AfterServices,
        };
        Self(Entry::new(order, plan_name(name), |boot| {
            boxed(|| run(boot.start))
        }))
    }
}

/// The declaration of a product.
///
/// One pointer: each method and the start task move it, and the content can be large.
#[must_use = "a declaration does nothing before `start`"]
pub struct System(Box<Declaration>);

struct Declaration {
    name: &'static str,
    base: Option<Base>,
    devices: Vec<Device>,
    formats: &'static [xila::executable::ExecutableFormat],
    programs: Vec<Program>,
    search_path: &'static str,
    entries: Vec<Entry>,
    sessions: Vec<Session>,
    on_failure: fn(&str, &dyn Display),
    #[cfg(all(feature = "network", not(target_os = "none")))]
    client_paths: Vec<&'static str>,
}

impl System {
    pub fn new(name: &'static str, base: Base) -> Self {
        Self(Box::new(Declaration {
            name,
            base: Some(base),
            devices: Vec::new(),
            formats: &[],
            programs: Vec::new(),
            search_path: "/applications/executables",
            entries: Vec::new(),
            sessions: Vec::new(),
            on_failure: |part, error| log::error!("Cannot start {part}: {error}"),
            #[cfg(all(feature = "network", not(target_os = "none")))]
            client_paths: Vec::new(),
        }))
    }

    pub fn name(&self) -> &'static str {
        self.0.name
    }

    /// Adds device files. A product that a shutdown stops declares [`Device::power`].
    pub fn devices(mut self, devices: impl IntoIterator<Item = Device>) -> Self {
        self.0.devices.extend(devices);
        self
    }

    /// Loads the accounts from the storage. On a new storage, the first login makes the
    /// first account. Without this, only root exists.
    pub fn accounts(mut self) -> Self {
        self.0
            .entries
            .push(Entry::new(Order::Accounts, "the accounts", |boot| {
                boxed(|| start::accounts(boot))
            }));
        self
    }

    /// Replaces the message in the log for a part that cannot start. The function gets the
    /// part, such as the path of a device, and the error. If it returns, the start
    /// continues. A product that needs the part ends the process or restarts here.
    pub fn on_failure(mut self, function: fn(part: &str, error: &dyn Display)) -> Self {
        self.0.on_failure = function;
        self
    }

    /// Starts the graphics. `start` gives the manager, or `None` if the product
    /// has no screen today. See [`graphics::run`].
    #[cfg(feature = "graphics")]
    pub fn graphics<F>(mut self, start: impl FnOnce(Start) -> F + 'static) -> Self
    where
        F: Future<Output = Option<&'static xila::graphics::Manager>> + 'static,
    {
        self.0
            .entries
            .push(Entry::new(Order::Graphics, plan_name("graphics"), |boot| {
                boxed(|| graphics::start(boot, start(boot.start)))
            }));
        self
    }

    /// Starts the network. `start` gives the network, or `None` if the hardware
    /// does not answer.
    #[cfg(feature = "network")]
    pub fn network<F>(mut self, start: impl FnOnce(Start) -> F + 'static) -> Self
    where
        F: Future<Output = Option<Network>> + 'static,
    {
        self.0
            .entries
            .push(Entry::new(Order::Network, plan_name("network"), |boot| {
                boxed(|| async { boot.network = start(boot.start).await })
            }));
        self
    }

    /// Mounts the network clients in `/devices/network`.
    #[cfg(feature = "network")]
    pub fn network_clients(mut self, clients: Clients) -> Self {
        #[cfg(not(target_os = "none"))]
        self.0.client_paths.extend(clients.paths());
        self.0.entries.push(clients.entry);
        self
    }

    /// Adds the handlers of other executable formats.
    pub fn executable_formats(
        mut self,
        formats: &'static [xila::executable::ExecutableFormat],
    ) -> Self {
        self.0.formats = formats;
        self
    }

    /// Adds programs.
    pub fn programs(mut self, programs: impl IntoIterator<Item = Program>) -> Self {
        self.0.programs.extend(programs);
        self
    }

    /// Where a shell looks for a program (`PATH`).
    pub fn search_path(mut self, path: &'static str) -> Self {
        self.0.search_path = path;
        self
    }

    /// Uses the saved time zone. Without this, no task has `TZ`.
    #[cfg(feature = "time-zone")]
    pub fn time_zone(mut self) -> Self {
        self.0.entries.push(Entry::new(
            Order::TimeZone,
            plan_name("time zone"),
            |boot| {
                let Managers {
                    task_manager,
                    virtual_file_system,
                    task,
                    ..
                } = *boot.start;
                boxed(|| async move {
                    xila::local_time::initialize(task_manager, virtual_file_system, task).await;
                })
            },
        ));
        self
    }

    /// Adds services. They start in this order, after the services of the system.
    pub fn services(mut self, services: impl IntoIterator<Item = Service>) -> Self {
        self.0
            .entries
            .extend(services.into_iter().map(Service::into_entry));
        self
    }

    /// Adds code that only this product has.
    pub fn steps(mut self, steps: impl IntoIterator<Item = Step>) -> Self {
        self.0.entries.extend(steps.into_iter().map(|step| step.0));
        self
    }

    /// Runs `program` in place of the graphical sessions, without a login, as the
    /// account `user`. It starts again when it ends. If it cannot start, the
    /// graphical sessions start.
    ///
    /// With [`Self::startup_file`], the program of the file wins. Only one program
    /// runs: of several calls, the first program that can start.
    pub fn execute(mut self, program: &'static str, arguments: &[&str], user: &str) -> Self {
        let configuration = Configuration {
            program: startup_application::Program::Command {
                command: program.into(),
                arguments: arguments.iter().copied().map(String::from).collect(),
            },
            user: user.into(),
        };
        self.0
            .entries
            .push(application::declared(program, configuration));
        self
    }

    /// Lets the owner of the device name the program in
    /// [`startup_application::CONFIGURATION_PATH`].
    pub fn startup_file(mut self) -> Self {
        self.0.entries.push(application::from_file());
        self
    }

    /// Adds sessions. Each one is a task with its own terminal.
    pub fn sessions(mut self, sessions: impl IntoIterator<Item = Session>) -> Self {
        self.0.sessions.extend(sessions);
        self
    }
}
