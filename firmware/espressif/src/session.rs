//! The sessions of a board: the console, and the screen if there is one.

use system::Session;

/// The command-line shell on the console. The mark of a new shell covers everything
/// that ran before it.
pub const CONSOLE: Session = Session::console(crate::SHELL_PATH)
    .before_each_start(drivers_espressif::console::request_main_stack_report);

/// The graphical shell on the screen.
#[cfg(feature = "graphical-shell")]
pub const GRAPHICAL: Session = Session::graphical(crate::GRAPHICAL_SHELL_PATH);

/// Selects the console and, when available, the graphical shell for a display.
pub const fn for_display(display_available: bool) -> &'static [Session] {
    #[cfg(feature = "graphical-shell")]
    if display_available {
        return &[CONSOLE, GRAPHICAL];
    }
    #[cfg(not(feature = "graphical-shell"))]
    let _ = display_available;
    &[CONSOLE]
}
