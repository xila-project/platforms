# 0016. Pointer drivers queue events so short taps are not lost

- Status: Accepted
- Date: 2026-11-20
- Source: Recorded (https://github.com/xila-project/platforms/pull/143)
- Crates: `xila-drivers-shared`
- Review trigger: taps are lost again in a browser test or the queue shows up in memory measurements

## Context
The pointer drivers kept only the latest pointer state. A press and its release
both arrived between two LVGL reads. The reads were about 33 ms apart. LVGL only
ever saw `Released`. The click was therefore lost (issue #142).

## Decision
The pointer drivers keep a queue of pointer events
(`drivers/shared/src/devices/pointer_queue.rs`), and LVGL reads the events in
order (platforms#143).

## Impact on the design priorities
Stability: short taps register. RAM: one small queue per pointer; not measured.
Flash memory, CPU time: negligible. Maintainability: one queue implementation
shared by the touch and mouse drivers.

## Alternatives that were rejected
Keeping only the latest state. Rejected by the lost-tap report; coalescing to
the latest state is exactly what loses the tap.

## Consequences
All pointer backends (touch controllers, mouse, injected Debug input) go
through the queue.

## References
- https://github.com/xila-project/platforms/pull/143.
- https://github.com/xila-project/platforms/issues/142.
- `drivers/shared/src/devices/pointer_queue.rs`.
