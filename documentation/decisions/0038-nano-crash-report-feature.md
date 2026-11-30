# 0038. Make the Nano 33 BLE crash report optional

- Status: Accepted
- Date: 2026-11-29
- Source: Recorded (https://github.com/xila-project/platforms/issues/296)
- Crates: `xila-nano-33-ble-example`
- Review trigger: the bootloader changes how it uses RAM or counts resets

## Context

Decision 0015 reserves the last 256 bytes of RAM for a crash record. The
record helps diagnose a crash but the board only needs the reset counter
to recover from repeated crashes.

## Decision

Enable `crash-report` to reserve the record and log the previous crash on
startup. The feature is off by default. Keep the existing 32 KiB stack,
flash partitions, and reset counter in both builds.

## Impact on the design priorities

Disabling the feature releases 256 bytes of RAM to the heap. A release
build with the feature off uses 386,248 bytes of flash. The same build
with the feature on uses 442,832 bytes. In both builds, the board enters
the bootloader after three crashes that happen before startup clears the
reset counter.

## Alternatives that were rejected

Keep the report in every build. This uses RAM and flash on boards that
do not need the report.

## Consequences

With the feature off, the next boot has no panic or fault message to log.
The stack starts at the end of RAM and the heap grows by 256 bytes.

## References

- [0015. Nano 33 BLE flash and RAM layout behind the Arduino bootloader](0015-nano-33-ble-memory-layout.md)
- https://github.com/xila-project/platforms/issues/296
- https://github.com/xila-project/workspace/issues/32
