# xila-drivers-espressif

## Console interrupts

Enable `terminal-interrupt` with `console`. The console task delivers
Control+C from the UART, USB Serial/JTAG and USB serial transports.
The UART interrupt handler records the request and wakes the console task.

## Service guard

The optional `service-guard` feature reserves four bytes of retained RAM.
They count the starts of the packaged services. After three starts that no
stable run follows, the firmware skips the services. With crash reports, the
limit is two. The firmware clears the count after 10 minutes of uptime, then
starts skipped services. The power controller clears the count before a
requested restart.

## Design decisions

- [0095. Guard packaged services after a reset](../../documentation/decisions/0095-guard-packaged-services-after-a-reset.md)
- [0106. Keep the Wi-Fi profile in a versioned JSON file without an address](../../documentation/decisions/0106-wifi-profile-without-address.md)
