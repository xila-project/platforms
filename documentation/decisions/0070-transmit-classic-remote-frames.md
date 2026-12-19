# 0070. Keep the requested length of a classic CAN remote frame

- Status: Accepted
- Date: 2026-12-15
- Source: Recorded (https://github.com/xila-project/platforms/issues/330)
- Crates: `xila-drivers-espressif`
- Review trigger: esp-hal can construct remote frames with nonzero lengths and request self-reception for them

## Context

A classic CAN remote frame requests 0 to 8 bytes and has no payload.
The frame constructor in esp-hal 1.3.0 checks the requested length
against the empty payload. Only zero succeeds. The self-reception
constructor always creates a data frame.

## Decision

Store the length alongside the esp-hal frame in the adapter. Use
esp-hal to receive all frames and to transmit frames it can represent.
For the remaining remote requests, write only the frame information
and identifier to the TWAI transmit buffer. Use the same bus-off,
transmit-buffer and error-passive checks as the blocking driver.

Use the esp-hal stop, configuration and start operations to change
the bit rate and mode, including from bus-off (where reset mode is
already active). Apply the active hardware filter again on restart,
drain the hardware receive FIFO alongside the software slot, and clear
any overrun status. Leave the pin drive mode as set at board startup; a
controller constructed in `Mode::Loopback` (`can-loopback`, open-drain
transmit) advertises `normal: false` in its capabilities and rejects
switching to `Mode::Normal` with `Error::Unsupported`.

## Impact on the design priorities

- RAM and flash memory: on the WT32-SC01 Plus (`can` on against `can` off),
  the `can` feature adds 23,120 bytes to the application image (from
  2,835,536 to 2,858,656 bytes: `.text` +21,628, `.rodata` +1,224,
  `.data` +280, `.bss` +0) and 280 bytes to static data (from 236,764 to
  237,044 bytes). Over decision 0069 (`2,858,272` bytes), this step adds
  384 bytes of application image and 0 bytes of static data. The adapter
  adds one byte (`length`) to the temporary frame (`TwaiFrame`) and one
  byte (`open_drain_transmit`) to `EspCan`, while the receive slot keeps
  the original 13-byte esp-hal frame. The adapter allocates no heap memory.
- CPU time: a remote request needs at most five register writes for the
  header and one for the command. Configuration changes stop and restart
  TWAI only when `open` changes the bit rate or mode, and filter changes
  restart it only when the new list differs from the active one.
- Security and stability: `open` validates the entire configuration before
  stopping the running controller, keeps the active hardware and software
  filters across restarts, drains stale receive entries from both the
  hardware FIFO and software slot, clears overrun status, and leaves the
  previous settings active on error. Switching from `Loopback` to `Normal`
  is rejected when startup selected open-drain transmit (`can-loopback`),
  avoiding weak pull-up operation on a transceiver bus without tracking
  GPIO pin drive state across chip families. `transmit_remote` repeats the
  bus-off, transmit-buffer, and error-passive checks of the blocking HAL
  driver.
- Maintainability: register writes stay isolated in `transmit_remote`
  and `RemoteHeader`, verified by host tests and QEMU register trace checks.

## Alternatives that were rejected

- A cast to the private frame representation depends on a Rust layout
  that esp-hal does not guarantee.
- A local copy of the complete driver duplicates the receive path,
  timing calculations and chip workarounds.
- A change to the Core interface adds no capability. It already passes
  the requested length separately from the data.

## Consequences

The associated frame type of `EspCan` changes to `CanFrame`. The CAN
device format stays the same. Restarting is expected to halt and drop any
accepted in-flight transmit frame
([#535](https://github.com/xila-project/platforms/issues/535) tracks the
hardware check), discards buffered receive frames, and resets both error
counters to 0 (with the listen-only errata setting REC to 128
on ESP32, ESP32-S2, ESP32-S3, and ESP32-C3). Keep the register writes
local to the adapter. Check them against the blocking transmit path on
each esp-hal update. A mode change to self-test from a normal-mode build
can still drive a connected bus.

## References

- [Remote frames and runtime configuration](https://github.com/xila-project/platforms/issues/330)
- [Hardware validation on WT32-SC01 and WT32-SC01 Plus](https://github.com/xila-project/platforms/issues/535)
- [Automated QEMU SocketCAN tests](https://github.com/xila-project/platforms/issues/536)
- [Espressif drivers](0019-espressif-esp-hal.md)
- [Receive readiness](0069-probe-filtered-twai-frames.md)
