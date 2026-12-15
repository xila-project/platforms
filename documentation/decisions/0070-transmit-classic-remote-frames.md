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
the bit rate and mode. Apply the active hardware filter again on
restart. Leave the pin drive mode as set at board startup.

## Impact on the design priorities

- RAM and flash memory: on the WT32-SC01 Plus with `can` (over decision
  0069), the application image grows by 2,656 bytes (from 2,858,272 to
  2,860,928 bytes) and static data stays unchanged at 237,044 bytes.
  The adapter adds one byte to the temporary frame (`TwaiFrame`), while
  the receive slot keeps the original 13-byte esp-hal frame. The adapter
  allocates no heap memory.
- CPU time: a remote request needs at most five register writes for the
  header and one for the command. Configuration changes stop and restart
  TWAI only when `open` changes the bit rate or mode.
- Security and stability: `open` validates the entire configuration before
  stopping the running controller, keeps the active hardware and software
  filters across restarts, and leaves the previous settings active on error.
  `transmit_remote` repeats the bus-off, transmit-buffer, and error-passive
  checks of the blocking HAL driver.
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
device format stays the same. Keep the register writes local to the
adapter. Check them against the blocking transmit path on each esp-hal
update. A mode change to self-test can still drive a connected bus.

## References

- [Remote frames and runtime configuration](https://github.com/xila-project/platforms/issues/330)
- [Hardware validation on WT32-SC01 and WT32-SC01 Plus](https://github.com/xila-project/platforms/issues/535)
- [Automated QEMU SocketCAN tests](https://github.com/xila-project/platforms/issues/536)
- [Espressif drivers](0019-espressif-esp-hal.md)
- [Receive readiness](0069-probe-filtered-twai-frames.md)
