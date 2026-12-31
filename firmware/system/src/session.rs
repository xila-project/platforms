//! What runs: the programs that use the console or the screen.

use alloc::string::String;

use xila::{
    executable::{self, ExecutableContext, Standard},
    lifecycle::{Action, SYSTEM},
    log, task,
};

use crate::boxed;

const CONSOLE: [&str; 3] = [
    "/devices/standard_io/input",
    "/devices/standard_io/output",
    "/devices/standard_io/error",
];
const NO_TERMINAL: [&str; 3] = [startup_application::NULL_DEVICE; 3];

/// A program of root that runs until a shutdown. A shell asks for a login itself, so
/// each session has its own user.
#[derive(Clone, Copy)]
pub struct Session {
    pub(crate) name: &'static str,
    pub(crate) graphical: bool,
    pub(crate) program: &'static str,
    pub(crate) arguments: &'static [&'static str],
    pub(crate) powers_off: bool,
    before: Option<fn()>,
}

impl Session {
    /// A session that reads and writes the console.
    pub const fn console(program: &'static str) -> Self {
        Self {
            name: "Console session",
            graphical: false,
            program,
            arguments: &[],
            powers_off: false,
            before: None,
        }
    }

    /// A session on the screen, without a terminal. A startup application replaces it.
    pub const fn graphical(program: &'static str) -> Self {
        Self {
            name: "Graphical session",
            graphical: true,
            ..Self::console(program)
        }
    }

    pub const fn arguments(mut self, arguments: &'static [&'static str]) -> Self {
        self.arguments = arguments;
        self
    }

    /// The end of the program powers the product off, with its exit status. Without
    /// this, the program starts again.
    pub const fn power_off_at_end(mut self) -> Self {
        self.powers_off = true;
        self
    }

    /// Calls `function` before each start of the program.
    pub const fn before_each_start(mut self, function: fn()) -> Self {
        self.before = Some(function);
        self
    }

    pub(crate) async fn run(
        &self,
        context: &'static ExecutableContext,
        task: task::TaskIdentifier,
    ) {
        while SYSTEM.is_running() {
            // The state of a launch is large, and this task waits for the program most
            // of the time. A separate heap block is free again after the launch.
            let status = match boxed(|| self.launch(context, task)).await {
                Ok(program) => program.join().await,
                // The supervisor may already be stopping the system.
                Err(_) if !SYSTEM.is_running() => return,
                Err(error) => {
                    log::error!("{}: cannot start {}: {error}", self.name, self.program);
                    if self.powers_off {
                        let _ = SYSTEM.request(Action::PowerOff, 1);
                    }
                    return;
                }
            };
            if self.powers_off {
                let _ = SYSTEM.request(Action::PowerOff, exit_status(status));
                return;
            }
            log::information!("{}: the program ended with status {status}", self.name);
        }
    }

    async fn launch(
        &self,
        context: &'static ExecutableContext,
        task: task::TaskIdentifier,
    ) -> executable::Result<task::JoinHandle<isize>> {
        let [input, output, error] = if self.graphical { NO_TERMINAL } else { CONSOLE };
        let files = context.virtual_file_system;
        let standard = Standard::open(&input, &output, &error, task, files, context).await?;
        let arguments = self.arguments.iter().copied().map(String::from).collect();
        if let Some(before) = self.before {
            before();
        }
        executable::execute(context, self.program, arguments, standard, None).await
    }
}

/// The exit status of the product for a program that ended with `status`.
pub fn exit_status(status: isize) -> u8 {
    status.unsigned_abs().min(255) as u8
}
