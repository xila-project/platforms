# xila-drivers-raspberry-pi

Runtime drivers of Xila for the Raspberry Pi RP2350, on
[`embassy-rp`](https://crates.io/crates/embassy-rp) 0.10.

| Module | Driver |
|---|---|
| `executor` | The Cortex-M executor of `drivers/shared` (`cortex-m-executor`), on core 0 |
| `memory` | The heap manager of `drivers/shared` (`cortex-m-heap`) |
| `time` | Unsynchronized wall clock: the chip keeps no time across a power cycle |
| `console` | The serial console of `drivers/shared` over USB CDC-ACM or UART0 |
| `random` | The true random number generator (TRNG), with its health checks on. A read fails with an error, never blocks, when the TRNG fails |
| `flash` | A partition of the QSPI flash as a block device for LittleFS |
| `reset` | Watchdog resets, the USB boot mode of the ROM, the power device. Watchdog scratch register 1 marks a running watchdog. The boot ROM keeps its reboot parameters in registers 2 and 3 and its boot vector in 4 to 7, so the board can rely on register 0 only |
| `watchdog` | The watchdog for the Xila watchdog supervisor |

The crate compiles to nothing on other targets, except the host unit tests of
`flash::logic`.

## Cargo features

| Feature | Default | Effect |
|---|---|---|
| `rp2350a` | Yes | Selects the RP2350A chip (Raspberry Pi Pico 2 and Pico 2 W) |
| `usb-console` | Yes | The console over the USB device controller |
| `uart-console` | No | The console over UART0 |
| `watchdog` | No | The `watchdog` module, for `task::watchdog::supervise` |

A firmware has one console: the first transport created takes the static
queues of `drivers_shared::serial_console`.

## Design decisions

- [0058](../../documentation/decisions/0058-raspberry-pi-pico-2-w-on-embassy-rp.md):
  the RP2350 drivers use embassy-rp and share the Cortex-M executor, the heap
  manager and the console with the Nordic drivers.
