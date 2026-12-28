# 0093. Interrupt a command at console input

- Status: Accepted
- Date: 2026-12-23
- Issue: [Applications #572](https://github.com/xila-project/applications/issues/572)
- Related: [UART reception](0078-receive-espressif-uart-console-input-in-the-interrupt.md)

## Context

A command can run without reading standard input. The line editor runs only
on a read. A second reader in the shell could take password or transfer data.

## Decision

Enable `terminal-interrupt` per board. Share one selection and the canonical
mode flag between a terminal and its receive path. Keep the existing input
path when the terminal has no foreground task or the command selects raw mode.

In canonical mode, discard the cancelled line and keep the bytes after the
last Control+C. End a blocked read once. The receiver must keep looking for
Control+C even when a command does not drain its queue.

On Nordic, Raspberry Pi and Unix, wait up to 200 ms for room. If the
queue remains full and a canonical command is active, drop excess bytes
to keep receiving Control+C. Recheck the selection after each wait. This
also covers a queue that filled before the command started. In raw mode
or without a selection, keep waiting for room. Each packet, or each read of up
to 256 bytes on Unix, waits again: a large paste delays the interrupt, and a
command that pauses for more than 200 ms loses input. A pending end of input does not stop
host reads while a command runs. An interrupt drops it.

Only the tasks that join the shell's interrupt receive it. A process that a
program starts itself, native or WebAssembly, does not receive it.

Use the task manager to validate a selection and deliver the interrupt.
The Espressif UART handler only flags the request and wakes the console task.
The same task handles USB. Clearing the selection discards a pending request.

On Unix, use Control+C as a line delimiter while a foreground task runs.
The host then releases the line to the input thread without sending a
process signal. Restore the original settings after the command
and on shutdown. With `terminal-interrupt`, the native example also handles
SIGQUIT this way. [Decision 0090](0090-read-native-input-only-when-it-is-ready.md)
keeps the host end-of-file key unchanged. Only the interrupt key needs
a temporary delimiter, so the host can report it without ending Xila.

Keep delivery and selection changes in the same critical section. Clearing
the selection must finish after any signal to the previous selection.

## Consequences

The feature needs no new task or input buffer. It adds one selection per
console. Delivery remains cooperative. The graphical Terminal has its own
input device and must provide its own control. Since 2026-12-28, the feature
of the Espressif firmware adds a Stop button to this application, and the
WT32-SC01 and WT32-SC01 Plus enable the feature by default.

A program with access to the terminal can clear the selection or replace
it with a task that it can signal. It can already disable this behavior by
setting raw mode. Core checks both registrations and signal permission at
delivery.

On Unix, the host interrupt key sends SIGINT again as soon as the shell clears
the selection. A key that repeats can send it before the line editor sets raw
mode. So the native example ignores SIGINT when standard input is a terminal.
SIGTERM and the power device (the `poweroff` command) still power Xila off.
`Ctrl+\` does so only while the terminal sends signals: not in the raw mode of
the shell prompt and not at a password prompt. Without the
feature, each Control+C during a command powers Xila off.

Two alternatives were rejected. To ignore SIGINT only for a short time after a
command needs a time limit that no rule gives. To keep the signal loses the
session by one key that repeats.
