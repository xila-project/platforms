//! Native shutdown: host signals, the lifecycle supervisor and the process
//! power device. Halting ends only this Xila process; the host is untouched.
use core::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use xila::lifecycle::{Action, SYSTEM, State, Supervisor};

/// Quiescence budget for tasks and guests after a request, in seconds.
static QUIESCE_BUDGET: AtomicU64 = AtomicU64::new(5);

/// What the user can do when a shutdown failed.
const FORCE_EXIT: &str = if cfg!(windows) {
    "press Control+C or close the window again"
} else if cfg!(target_os = "macos") {
    "send SIGTERM or close the window again"
} else {
    "send SIGTERM"
};

#[cfg(unix)]
unsafe extern "C" {
    fn signal(number: i32, handler: usize) -> usize;
    fn _exit(status: i32) -> !;
}

/// Async-signal-safe: one atomic request, or `_exit` when a shutdown is
/// already in progress (forced exit: data LittleFS has not committed is lost,
/// the last committed state stays on disk). The forced exit restores the host
/// terminal settings first.
#[cfg(unix)]
extern "C" fn on_signal(number: i32) {
    let status = 128 + number;
    if SYSTEM.request(Action::PowerOff, status as u8).is_err() {
        drivers_std::console::restore_terminal();
        unsafe { _exit(status) };
    }
    // Legacy broadcast for native guest runners; the supervisor also signals
    // each guest's task.
    wasm::request_shutdown();
}

/// A handler, not `SIG_IGN`: a host program that Xila starts must not inherit an
/// ignored SIGINT.
#[cfg(all(unix, feature = "terminal-interrupt"))]
extern "C" fn ignore_signal(_: i32) {}

#[cfg(unix)]
fn handler_of(_number: i32) -> extern "C" fn(i32) {
    // Control+C at a terminal belongs to the foreground command. A repeated key
    // must not power Xila off between the command and the next prompt.
    #[cfg(feature = "terminal-interrupt")]
    if _number == 2 && std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        return ignore_signal;
    }
    on_signal
}

/// Handles the console events of Windows. Windows calls this function on its own
/// thread, so it can use each function of the standard library.
#[cfg(windows)]
unsafe extern "system" fn on_console_event(event: u32) -> i32 {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT};

    // The exit status of a program that Control+C ended on Unix.
    const STATUS: u8 = 130;

    if event == CTRL_C_EVENT && drivers_std::console::cancel_hidden_input() {
        return 1;
    }
    if event == CTRL_CLOSE_EVENT {
        // Windows ends the process 5 seconds after this event. Keep time to
        // commit the storage.
        QUIESCE_BUDGET.store(3, Ordering::Release);
    }
    let requested = SYSTEM.request(Action::PowerOff, STATUS).is_ok();
    wasm::request_shutdown();
    if matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT) {
        if !requested {
            drivers_std::console::restore_terminal();
            std::process::exit(i32::from(STATUS));
        }
    } else {
        // Windows ends the process when the handler of a closed console
        // returns. Xila ends the process itself before.
        std::thread::sleep(Duration::MAX);
    }
    1
}

/// Stops Xila when the user closes the window. During a shutdown, this changes
/// nothing. After a failed shutdown, it forces the exit.
pub fn request_power_off() {
    match SYSTEM.request(Action::PowerOff, 0) {
        Ok(()) => wasm::request_shutdown(),
        Err(State::Failed) => {
            drivers_std::console::restore_terminal();
            std::process::exit(1);
        }
        Err(_) => {}
    }
}

/// Route SIGINT and SIGTERM to a lifecycle request (exit status 128 + signal).
/// With `terminal-interrupt`, SIGQUIT does the same, and SIGINT does nothing
/// when standard input is a terminal. On Windows, Control+C and the end of the
/// console do the same. The end of a Windows session, and "Quit" in the Dock of
/// macOS, still stop the process at once (xila-project/platforms#804).
pub fn install_signal_handlers() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

        // SAFETY: The handler is a function that is always valid.
        let installed = unsafe { SetConsoleCtrlHandler(Some(on_console_event), 1) };
        assert_ne!(installed, 0, "failed to install the console handler");
    }
    #[cfg(unix)]
    for number in [
        2,
        #[cfg(feature = "terminal-interrupt")]
        3,
        15,
    ] {
        // SIG_ERR is (sighandler_t)-1.
        let previous = unsafe { signal(number, handler_of(number) as *const () as usize) };
        assert_ne!(previous, usize::MAX, "failed to install signal {number}");
    }
}

/// Run the shutdown pipeline, requesting power-off with `status` unless a
/// request (command or signal) already won. On success the power device
/// exits the process. Returns only if shutdown failed: the process then
/// stays alive with every resource retained, until the user forces the exit.
pub async fn finish(
    virtual_file_system: &'static xila::virtual_file_system::VirtualFileSystem,
    time_manager: &'static xila::time::Manager<'static>,
    task: xila::task::TaskIdentifier,
    services: &[xila::task::TaskIdentifier],
    status: u8,
) {
    let _ = SYSTEM.request(Action::PowerOff, status);
    let supervisor = Supervisor {
        virtual_file_system,
        time_manager,
        task,
        services,
        budget: Duration::from_secs(QUIESCE_BUDGET.load(Ordering::Acquire)),
    };
    if let Err(error) = supervisor.run(&SYSTEM, &mut ()).await {
        drivers_std::console::restore_terminal();
        eprintln!(
            "Shutdown failed: {error}. Resources are retained; {FORCE_EXIT} to force exit (uncommitted data is lost)."
        );
    }
}

/// Exit status for a shell that returned `status`.
pub fn shell_status(status: isize) -> u8 {
    status.unsigned_abs().min(255) as u8
}
