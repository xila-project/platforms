# 0101. Retry an interrupted Wi-Fi startup one time

- Status: Accepted (the two markers are superseded by [0122](0122-keep-the-radio-start-record-in-one-file.md))
- Date: 2026-12-25
- Source: Recorded (this change)
- Crates: `xila-drivers-espressif`
- Review trigger: The radio library returns an error for each startup fault and no longer stops the chip.

## Context

The firmware writes a marker before it starts the radio and removes it after
the start. A marker at boot shows that the start did not return: a watchdog
reset, a panic, a brownout or a power cut. The firmware then left the radio off
at each boot, until a person enabled it. A board without a screen lost its
network after one power cut at the wrong time.

## Decision

An interrupted start gets one automatic retry. A second marker records it. A
successful start, and a handled startup error, remove both markers.

When both markers exist at boot, the retry was also interrupted. The firmware
removes the retry marker and keeps the radio off at this boot. The next boot
tries one more time.

A startup marker without attributes counts as present. A power cut during the
creation of the marker leaves this state.

## Alternatives that were rejected

- Keep the radio off at each later boot when both markers exist. A board
  without a screen would then need a person after two short power cuts.
- Retry after each power-up, by the reset cause. A chip-level brownout reset
  reports the same cause as a power-up
  ([decision 0095](0095-guard-packaged-services-after-a-reset.md)). A weak
  supply could then restart the board at each radio start, without an end.
- Count more retries in a file. It needs more code and more flash writes.
- Keep the count in RTC memory. A power cut clears it, so it has the same fault
  as the reset cause.

## Consequences

- A fault that stops each radio start costs two resets. Then each restart from
  another cause gives at most one more failed start and one reset. The radio
  fault alone does not restart the board without an end.
- With `services` and `crash`, the service guard permits two starts
  ([decision 0095](0095-guard-packaged-services-after-a-reset.md)). Two resets
  from the radio thus also skip the packaged services for 10 minutes.
