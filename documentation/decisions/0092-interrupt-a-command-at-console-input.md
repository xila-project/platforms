# 0092. Interrupt a command at console input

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
Control+C even when a command does not drain its queue. Drop excess bytes
from a full queue during a canonical foreground command.

Use the task manager to validate a selection and deliver the interrupt.
The Espressif UART handler only flags the request and wakes the console task.
The same task handles USB. Clearing the selection discards a pending request.

On Unix, use Control+C as a line delimiter while a foreground task runs.
The host then releases the line to the input thread without sending a
process signal. Restore the original settings after the command.

## Consequences

The feature needs no new task or input buffer. It adds one selection per
console. Delivery remains cooperative. The graphical Terminal has its own
input device and must provide its own control.
