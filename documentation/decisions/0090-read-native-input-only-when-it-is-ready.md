# 0090. Read native input only when it is ready

- Status: Accepted (extends 0059)
- Date: 2026-12-23
- Source: Recorded (https://github.com/xila-project/platforms/issues/494)
- Crates: `xila-drivers-std`
- Review trigger: a host where `poll` does not report input of a terminal

## Context

The native console reads standard input on a dedicated thread. The read starts
before a program sets its terminal mode. Linux keeps the mode that the terminal
had when a read started. A read that started in the raw mode of the line editor
gets no end of file after a change to canonical mode. Thus a program lost the
first end-of-file key.

A later end-of-file key ended standard input for all of Xila, and Xila stopped.
On a terminal, an end of file applies to one read only.

## Decision

On Unix hosts, the reader thread waits with `poll` until input is ready, and
then reads the descriptor. The read starts in the current terminal mode.

On a terminal, a read of zero bytes gives one read of zero bytes to Xila.
Standard input does not end. The reader thread waits until a task takes that
end of file, so a terminal that hung up cannot keep the thread busy. A pipe or a
file that ends still ends standard input.

## Impact on the design priorities

The change is in the host driver only. It adds no code or static data to a
board image.

## Alternatives that were rejected

- **Give the end-of-file character as an end-of-line byte in canonical mode**,
  as for hidden input. The driver must then keep the host settings changed in
  the mode in which it restores them today.
- **Wake the pending read on each mode change.** It needs a second descriptor,
  and each mode change must write to it.

## Consequences

- The end-of-file key ends the program that reads standard input. The shell
  continues.
- The interrupt key of hidden input keeps the method of decision 0059.

## References

- `drivers/std/src/console.rs`
- [Decision 0059](0059-cancel-hidden-native-input-as-end-of-input.md)
