# 0087. Restart the Espressif boards by software after a panic

- Status: Accepted
- Date: 2026-12-22
- Source: Recorded (https://github.com/xila-project/platforms/issues/635)
- Crates: `xila-firmware-espressif`
- Review trigger: a board gets a watchdog timeout below ten seconds, a firmware starts the second core, or a tool needs the stopped state after a panic

## Context

Without the `crash` feature, the panic handler of an Espressif board wrote the
message and then stopped in a loop. The hardware watchdog reset the board 30
to 60 seconds later. The user saw a stopped screen during that time. A board
without the `watchdog` feature stayed stopped, and so did a board that
panicked before the watchdog started. `crash` is off by default.

## Decision

`firmware::panic::restart` is the one implementation for all Espressif
boards. The board gives a function that sends the message on its console. The
sequence is:

1. Enter a critical section.
2. Send the message.
3. Wait five seconds.
4. Restart the chip with `esp_hal::system::software_reset`.

Five seconds are sufficient to see that the board stopped and to read the
start of the message. If each start panics, `espflash` has the same time to
connect between two restarts. The delay also empties the transmit buffer of
the UART, which holds 128 bytes, or 11 ms at 115200 baud. The delay is much
shorter than the watchdog timeouts, so the watchdog does not cut it unless the
executor was already blocked for most of the timeout.

The critical section masks the interrupts of the core that panicked. The Wi-Fi
scheduler can thus not continue another thread on that core. The delay reads a
hardware counter in a loop. It needs no interrupt and no allocation.

No firmware starts the second core at present. If a firmware starts it, a
panic also stops the other core when that core next enters a critical section.

The USB Serial/JTAG console of the WT32-SC01 Plus returns an error after 50 ms
if no host reads it. A board without a USB host thus also restarts.

A build with `crash` does not change. It saves the report and restarts at once.
After three crashes in a row it stops until the watchdog resets the board,
which limits the reports that it writes to flash.

The other boards do not change. The Raspberry Pi Pico 2 W, the
STM32F746G-DISCO and the Nano 33 BLE already restart from their panic
handlers.

## Impact on the design priorities

- RAM and flash memory: static RAM does not change. The code and the read-only
  data grow by 128 bytes on the WT32-SC01 Plus, 640 bytes on the ESP32-S3 QEMU
  board and 394 bytes on the ESP32-C3 QEMU board. Measured on 2026-12-23 with
  Rust 1.100.0. The WT32-SC01 Plus and ESP32-S3 QEMU builds used a reduced
  feature set.
- CPU time: no effect before a panic.
- Security and stability: a panic no longer leaves a board stopped. A firmware
  on trial that panics before it confirms itself goes back to the previous
  slot, because the bootloader rejects a slot that did not confirm itself at
  each type of reset.
- Maintainability: one function replaces the loop of ten boards.

## Alternatives that were rejected

- Restart without a delay. A person cannot read the message. If each start
  panics, the serial port gives no quiet time to connect.
- A longer delay, such as 10 seconds. It makes the board unavailable for longer
  and gives no more information, because a serial program keeps the message.
- Enable `crash` by default. It adds more than 43 KB to the image of each WT32
  board.
- A shorter watchdog timeout. A long operation of the executor would reset the
  board (decision 0042).
- Park the other core with `CpuControl::park_core`. The call waits forever if
  the other core masks its interrupts. A hardware stall of the other core can
  stop it while it holds the lock of the ESP32 clock, and the delay then never
  ends.
- A Cargo feature that keeps the board stopped. No test and no tool needs it.

## Consequences

A panic at each start gives a restart loop with a period of five seconds plus
the start time. No counter stops the loop. The board sends its message at each
turn. On the ESP32-C3 QEMU board, a start with an existing file system changes
no flash sector.

If one core stops in a critical section without a panic, a panic of the other
core waits for that critical section. Only the watchdog then resets the board.

A debugger must halt the core during the five seconds to examine the state, or
set a breakpoint on `firmware::panic::restart`.

## References

- [Restart quickly after a panic](https://github.com/xila-project/platforms/issues/635)
- [Two firmware slots and the rollback bootloader](0073-wt32-sc01-plus-two-firmware-slots.md)
- [Hardware watchdogs](0042-watchdogs-on-embedded-boards.md)
- [Post-mortem crash reports](https://github.com/xila-project/core/issues/900)
