# 0059. Cancel hidden native input as end of input

- Status: Accepted (supersedes 0057)
- Date: 2026-12-13
- Source: Recorded (https://github.com/xila-project/platforms/issues/477)
- Crates: `xila-drivers-std`
- Review trigger: the native console gets a foreground task that can receive an interrupt, or a canonical reader without hidden input needs the end-of-file key to work after raw input

## Context

The `sudo` command reads the input terminal settings and checks that echo is
off before it prompts. Decision 0057 makes the host terminal supply these
settings. It keeps the host signal characters during hidden input.

This has two faults. The interrupt key (Ctrl+C) sends `SIGINT`, and the native
example powers off on `SIGINT`. The end-of-file key (Ctrl+D) is lost when the
host read of the reader thread started in raw mode, and the next line becomes
the password.

## Decision

On Linux and macOS, the standard input device reads and changes the host
terminal settings with `termios`. The host line discipline hides password
input, erases characters and handles line breaks. The shell requests raw input
for command editing. The driver saves the host settings until the caller
restores the original Xila attributes. Raw input keeps the host output
processing and connection settings.

Hidden canonical input gives no special meaning to the interrupt, quit and
end-of-file keys. The host interrupt and end-of-file characters become
additional end-of-line characters (`VEOL` and `VEOL2`). The host then sends the
line to a pending read, in either mode. The driver reads the last byte of the
line:

- The interrupt key drops the line. The next read returns zero bytes once.
- The end-of-file key sends the bytes before it. On an empty line, the next
  read returns zero bytes once.

Standard input does not end. A password prompt treats a read of zero bytes as
a cancel. For a cancel, the driver writes the line break that Enter writes.

The native example does not handle `SIGQUIT`, so the quit character stays
disabled. Exit paths that skip the normal restore call `restore_terminal`: the
panic hook, the forced exit on a second signal, a failed shutdown and the
power device. This function only calls `tcsetattr` on the settings from before
the first change, so signal handlers can call it.

Each standard stream reports its own terminal status. Redirected input refuses
terminal attribute requests, so it cannot receive a `sudo` prompt.

## Impact on the design priorities

The change is in the host driver only. It adds no code or static data to a
board image.

## Alternatives that were rejected

- **Give the interrupt key to the prompt as an ordinary byte.** Each password
  prompt must then handle it, which needs a change in Applications. The
  end-of-file key stays lost.
- **Read hidden input in raw mode.** Each prompt must then erase characters.
- **Wake the pending host read on each mode change.** It needs a second
  descriptor and a `poll` loop. It does not stop `SIGINT`.
- **Send `SIGINT` to the foreground task.** The native console has no
  foreground task.
- **Use the terminal wrapper of the boards.** It expects raw bytes, so the
  driver must change the host terminal settings before the wrapper can handle
  input.

## Consequences

- At the login prompts that hide input, the interrupt and end-of-file keys end
  the session, and Xila stops with status 0.
- `SIGQUIT` from another process still ends Xila with echo off.
- In canonical input that is not hidden, the end-of-file key was lost when the
  host read started in raw mode.
  [Decision 0089](0089-read-native-input-only-when-it-is-ready.md) corrects this.

## References

- `drivers/std/src/console.rs`, `drivers/std/src/console/terminal.rs`
- [Decision 0057](0057-use-host-terminal-settings-for-native-console.md)
- https://github.com/xila-project/platforms/issues/367
