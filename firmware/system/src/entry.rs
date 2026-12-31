//! The parts of the start that a product adds, and their order.

use alloc::boxed::Box;
use core::fmt::Display;

#[cfg(feature = "network")]
use crate::Network;
use crate::{BoxedFuture, Declaration, Start, boxed};
use xila::{executable::ExecutableContext, log, task};

/// The order of the start. A product adds an [`Entry`] at each value but
/// [`Order::Programs`] and [`Order::Sessions`], which [`crate::System::start`] does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Order {
    AfterDevices,
    Accounts,
    AfterAccounts,
    #[cfg(feature = "graphics")]
    Graphics,
    AfterGraphics,
    #[cfg(feature = "network")]
    Network,
    #[cfg(feature = "network")]
    NetworkClients,
    /// The programs and the environment.
    Programs,
    #[cfg(feature = "time-zone")]
    TimeZone,
    AfterPrograms,
    /// Before the services: a product can hide the log when they run.
    StartupFile,
    StartupProgram,
    /// The services that a shutdown does not stop.
    SystemServices,
    /// The other services. A shutdown stops each task from here on.
    Services,
    AfterServices,
    #[cfg(feature = "boot-splash")]
    EndOfSplash,
    /// The startup application, in place of the graphical sessions.
    Application,
    Sessions,
}

/// The state of the start.
pub(crate) struct Boot {
    pub start: Start,
    pub system: Box<Declaration>,
    /// What the programs and the services get. It exists after the network.
    pub context: Option<&'static ExecutableContext>,
    #[cfg(feature = "graphics")]
    pub graphics: Option<&'static xila::graphics::Manager>,
    #[cfg(feature = "network")]
    pub network: Option<Network>,
}

type Run = Box<dyn for<'a> FnOnce(&'a mut Boot) -> BoxedFuture<'a, ()>>;

/// One part of the start. Only a product that adds it links its code.
pub(crate) struct Entry {
    pub order: Order,
    pub name: &'static str,
    pub needs_network: bool,
    run: Run,
}

impl Entry {
    pub fn new(
        order: Order,
        name: &'static str,
        run: impl for<'a> FnOnce(&'a mut Boot) -> BoxedFuture<'a, ()> + 'static,
    ) -> Self {
        Self {
            order,
            name,
            needs_network: false,
            run: Box::new(run),
        }
    }
}

/// A name that only the plan shows. The image of a board has no plan, so it does not
/// hold the text.
pub(crate) const fn plan_name(name: &'static str) -> &'static str {
    if cfg!(target_os = "none") { "" } else { name }
}

impl Boot {
    pub fn context(&self) -> &'static ExecutableContext {
        self.context.expect("No program or service runs yet")
    }

    pub fn has_graphics(&self) -> bool {
        #[cfg(feature = "graphics")]
        return self.graphics.is_some();
        #[cfg(not(feature = "graphics"))]
        false
    }

    pub fn has_network(&self) -> bool {
        #[cfg(feature = "network")]
        return self.network.is_some_and(|network| network.has_interface);
        #[cfg(not(feature = "network"))]
        false
    }

    /// Reports a part that cannot start.
    pub fn failed(&self, part: &str, error: &dyn Display) {
        (self.system.on_failure)(part, error);
    }

    /// Runs the entries before `end` in their order. Entries of the same order run in
    /// the order of the declaration.
    pub async fn run_before(&mut self, end: Order) {
        while let Some((index, _)) = self
            .system
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.order < end)
            .min_by_key(|(_, entry)| entry.order)
        {
            let entry = self.system.entries.remove(index);
            if entry.needs_network && !self.has_network() {
                log::information!("{}: not started, because there is no network", entry.name);
                continue;
            }
            (entry.run)(self).await;
            task::yield_now().await;
        }
    }
}

type Task = Box<dyn FnOnce(task::TaskIdentifier) -> BoxedFuture<'static, ()>>;

/// Runs `run` in a new task with this name, a child of `parent`.
///
/// The task manager has one copy of its code for each type of task. All tasks of this
/// function have the same type, which saves about 1 KB for each one.
pub fn spawn<F: Future<Output = ()> + 'static>(
    task_manager: &'static task::Manager,
    parent: task::TaskIdentifier,
    name: &str,
    run: impl FnOnce(task::TaskIdentifier) -> F + 'static,
) -> impl Future<Output = Result<(), task::Error>> {
    spawn_task(
        task_manager,
        parent,
        name,
        Box::new(|task| boxed(|| run(task))),
    )
}

async fn spawn_task(
    task_manager: &'static task::Manager,
    parent: task::TaskIdentifier,
    name: &str,
    run: Task,
) -> Result<(), task::Error> {
    let spawned = task_manager.spawn(parent, name, None, run).await;
    spawned.map(drop)
}

impl Start {
    /// [`spawn`], as a child of the start task.
    pub fn spawn<F: Future<Output = ()> + 'static>(
        self,
        name: &str,
        run: impl FnOnce(task::TaskIdentifier) -> F + 'static,
    ) -> impl Future<Output = Result<(), task::Error>> {
        spawn(self.task_manager, self.task, name, run)
    }
}
