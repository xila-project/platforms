# xila-drivers-espressif

## Console interrupts

Enable `terminal-interrupt` with `console`. The console task delivers
Control+C from the UART, USB Serial/JTAG and USB serial transports.
The UART interrupt handler records the request and wakes the console task.
