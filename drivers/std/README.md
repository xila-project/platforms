# xila-drivers-std

## Host console

On Unix, enable `terminal-interrupt` and initialize `console::INTERRUPT`
with the task manager. The input thread handles Control+C while a command
runs in canonical mode. The driver restores the host interrupt key when
the shell clears the selection. Raw input keeps the byte.

While a command runs in canonical mode, a full input queue waits up to 200 ms
for room. Then the input thread drops the bytes that it read, and repeats this
wait for each read of up to 256 bytes. A command that pauses for more than
200 ms loses input.

A second Control+C between the end of a command and the next prompt still
stops Xila, because the host interrupt key works again there.
