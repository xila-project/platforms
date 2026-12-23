# xila-drivers-std

## Host console

On Unix, enable `terminal-interrupt` and initialize `console::INTERRUPT`
with the task manager. The input thread handles Control+C while a command
runs in canonical mode. The driver restores the host interrupt key when
the shell clears the selection. Raw input keeps the byte.
