//! The application that replaces the graphical sessions.

use startup_application::{Application, CONFIGURATION_PATH, Configuration, Error};
use xila::{executable::ExecutableContext, log, task::TaskIdentifier};

use crate::{
    Session, boxed,
    entry::{Boot, Entry, Order, plan_name},
};

/// The program that the owner of the device names. It has priority.
pub(crate) fn from_file() -> Entry {
    Entry::new(Order::StartupFile, plan_name(CONFIGURATION_PATH), |boot| {
        boxed(|| async {
            let start = boot.start;
            let found = startup_application::load(
                start.virtual_file_system,
                start.users_manager,
                start.task,
            )
            .await;
            if let Some(application) = found.transpose() {
                boot.use_application(application);
            }
        })
    })
}

/// The program that the product names.
pub(crate) fn declared(program: &'static str, configuration: Configuration) -> Entry {
    Entry::new(Order::StartupProgram, plan_name(program), |boot| {
        boxed(|| async {
            if boot.has_application() {
                return;
            }
            let start = boot.start;
            let application = startup_application::resolve(
                start.virtual_file_system,
                start.users_manager,
                start.task,
                configuration,
            )
            .await;
            boot.use_application(application);
        })
    })
}

impl Boot {
    fn has_application(&self) -> bool {
        let mut entries = self.system.entries.iter();
        entries.any(|entry| entry.order == Order::Application)
    }

    /// A program that cannot start gives a message, and the next one follows.
    fn use_application(&mut self, application: Result<Application, Error>) {
        match application {
            Ok(application) => {
                log::information!(
                    "Startup application {}",
                    startup_application::describe(&application)
                );
                self.system
                    .entries
                    .push(Entry::new(Order::Application, "", |boot| {
                        boxed(|| start(boot, application))
                    }));
            }
            Err(error) => log::error!("Startup application: {error}"),
        }
    }
}

/// Runs the application in a task of its own, in place of the graphical sessions.
async fn start(boot: &mut Boot, application: Application) {
    let mut fallback = None;
    let has_graphics = boot.has_graphics();
    boot.system.sessions.retain(|session| {
        if session.graphical && has_graphics {
            fallback.get_or_insert(*session);
        }
        !session.graphical
    });
    let context = boot.context();
    boot.start
        .spawn("Application session", move |task| {
            run(context, task, application, fallback)
        })
        .await
        .expect("Failed to spawn a session");
}

/// Runs the application, or the graphical session if the application cannot start.
async fn run(
    context: &'static ExecutableContext,
    task: TaskIdentifier,
    application: Application,
    fallback: Option<Session>,
) {
    let Err(error) = startup_application::run(context, task, &application).await else {
        return;
    };
    log::error!("Application session: {}: {error}", application.name);
    let Some(fallback) = fallback else {
        return;
    };
    // The shell logs a user in itself, from the identity of root.
    if let Err(error) = startup_application::leave(context, task) {
        log::error!("Application session: {error}");
        return;
    }
    log::warning!("Application session: starting {} instead", fallback.program);
    fallback.run(context, task).await;
}
